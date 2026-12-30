//! A small immediate-mode control kit: every frame describes the window, `Mem` keeps what must last.
use crate::{
    config::Hotkey,
    gfx::*,
    motion::{self, BOUNCE, FEEDBACK, FOLLOW, Moving, Spring},
    smooth::Smooth,
    theme::Theme,
};
use std::{collections::HashMap, time::Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Segoe Fluent Icons code points.
pub mod glyph {
    pub const CLOSE: char = '\u{E711}';
    pub const UPLOAD: char = '\u{E898}';
    pub const EDIT: char = '\u{E70F}';
    pub const TEXT: char = '\u{E8E9}';
    pub const PIN: char = '\u{E718}';
    pub const FOLDER: char = '\u{E838}';
    pub const DELETE: char = '\u{E74D}';
    pub const CHECK: char = '\u{E73E}';
    pub const OPEN: char = '\u{E8A7}';
    pub const COPY: char = '\u{E8C8}';
    pub const DOWN: char = '\u{E70D}';
    pub const WARN: char = '\u{E7BA}';
    pub const CROP: char = '\u{E7A8}';
    pub const HISTORY: char = '\u{E81C}';
    pub const CHAT: char = '\u{E8BD}';
    pub const BRUSH: char = '\u{E790}';
    pub const CLOUD: char = '\u{E753}';
    pub const KEYS: char = '\u{E765}';
    pub const APPS: char = '\u{E71D}';
    pub const GEAR: char = '\u{E713}';
    pub const PAUSE: char = '\u{E769}';
    pub const PLAY: char = '\u{E768}';
    pub const POWER: char = '\u{E7E8}';
    pub const PICTURE: char = '\u{E8B9}';
    pub const PASTE: char = '\u{E77F}';
    pub const UNDO: char = '\u{E7A7}';
    pub const REDO: char = '\u{E7A6}';
    pub const PEN: char = '\u{E76D}';
    pub const MARKER: char = '\u{E7E6}';
    pub const ERASER: char = '\u{E75C}';
    pub const LETTER: char = '\u{E8D2}';
    pub const SAVE: char = '\u{E74E}';
    pub const TURN: char = '\u{E7AD}';
    pub const ACROSS: char = '\u{E8AB}';
    pub const UPDOWN: char = '\u{E8CB}';
    pub const DROPPER: char = '\u{EF3C}';
    pub const CLOCK: char = '\u{E823}';
    pub const HELP: char = '\u{E9CE}';
    pub const GLOBE: char = '\u{E774}';
}

#[derive(Default)]
pub struct Input {
    pub x: f32,
    pub y: f32,
    pub inside: bool,
    pub pressed: bool,
    pub released: bool,
    pub wheel: f32,
    /// Key, ctrl held, shift held.
    pub keys: Vec<(u16, bool, bool)>,
    pub chars: String,
    /// First half of an emoji, which Windows sends in two messages.
    pub half: u32,
    pub hotkey: Option<Hotkey>,
}
impl Input {
    pub fn end_frame(&mut self) {
        (self.pressed, self.released, self.wheel, self.hotkey) = (false, false, 0.0, None);
        self.keys.clear();
        self.chars.clear();
    }
    pub fn take(&mut self, k: VIRTUAL_KEY) -> bool {
        match self.keys.iter().position(|x| x.0 == k.0) {
            Some(i) => {
                self.keys.remove(i);
                true
            }
            None => false,
        }
    }
}

struct Menu {
    id: u64,
    at: R,
    items: Vec<String>,
    sel: usize,
    hover: usize,
    /// First visible row, when there are too many to show.
    top: f32,
}

#[derive(Default)]
struct Edit {
    id: u64,
    caret: usize,
    all: bool,
    /// Half-finished text that isn't a valid value yet.
    draft: Option<String>,
    /// When something was last typed, so the caret doesn't blink meanwhile.
    since: Option<Instant>,
}

/// A row of a page that finds its new place when others come or go.
struct Row {
    to: f32,
    off: f32,
    seen: f32,
    round: u32,
    /// What to show of it while it fades away.
    left: Option<(String, String, R, f32)>,
}
struct Words {
    now: String,
    was: String,
    t: f32,
}

/// The highlight under the pointer. It slides from one control to the next one like it.
struct Hot {
    kind: u64,
    at: [Moving; 4],
    rad: f32,
    press: Moving,
    shown: f32,
    /// Seconds since the pointer left.
    left: f32,
    fresh: bool,
}

#[derive(Default)]
pub struct Mem {
    anim: HashMap<u64, f32>,
    /// How fast springs are moving.
    pace: HashMap<u64, f32>,
    hot: Option<Hot>,
    /// An icon that is jumping, and since when.
    hop: Option<(u64, Instant)>,
    /// When a line that is too long started to pass by, and which text that was.
    lines: HashMap<u64, (Instant, u64)>,
    /// The list that just closed, and for how long.
    gone: Option<(Menu, f32)>,
    scrolled: Option<Instant>,
    /// The row under the pointer, how much its icons grow, and whether this frame moved that on.
    lens: (u64, f32, bool),
    /// Where the rows of a page are, and which page that is.
    flow: HashMap<u64, Row>,
    page: u64,
    round: u32,
    settled: bool,
    /// What something showed last, and how far the new one has come in.
    news: HashMap<u64, (u64, f32)>,
    words: HashMap<u64, Words>,
    /// Where and when a control was pressed last, for the light that spreads from there.
    bloom: Option<(u64, f32, f32, Instant)>,
    heights: HashMap<u64, f32>,
    active: u64,
    pub focus: u64,
    pub keyboard: bool,
    order: Vec<u64>,
    menu: Option<Menu>,
    picked: Option<(u64, usize)>,
    edit: Edit,
    recording: u64,
    pub scroll: f32,
    /// Something is still moving; draw another frame.
    pub busy: bool,
    last: Option<Instant>,
    dt: f32,
    /// Control the mouse rests on, and since when.
    rest: Option<(u64, Instant)>,
    tip: Option<(String, R)>,
    /// Draw again after this many milliseconds, even if nothing moves.
    pub wake: Option<u32>,
}

impl Hot {
    fn draw(&self) -> (R, f32, f32) {
        let [x, y, w, h] = self.at.map(|m| m.x);
        (r(x, y, w.max(1.0), h.max(1.0)).inset(2.0 * self.press.x), self.rad, self.shown)
    }
}

impl Mem {
    /// Ease a value towards `to`. Keeps the window redrawing until it settles.
    pub fn ease(&mut self, id: u64, to: f32, ms: f32) -> f32 {
        let v = self.anim.entry(id).or_insert(to);
        *v += (to - *v) * (1.0 - (-self.dt * 3500.0 / ms.max(1.0)).exp());
        if (to - *v).abs() < 0.004 * to.abs().max(1.0) {
            *v = to
        } else {
            self.busy = true
        }
        *v
    }
    /// Like `ease`, but with some swing: `omega` is how fast, `zeta` how soon it calms down.
    pub fn spring(&mut self, id: u64, to: f32, omega: f32, zeta: f32) -> f32 {
        let mut v = *self.anim.entry(id).or_insert(to);
        let pace = self.pace.entry(id).or_insert(0.0);
        if self.dt > 1.0 || (to - v).abs() < 0.002 * to.abs().max(1.0) && pace.abs() < 0.05 * to.abs().max(1.0) {
            (v, *pace) = (to, 0.0);
        } else {
            (v, *pace) = motion::spring(v, *pace, to, (omega, zeta), self.dt);
            self.busy = true;
        }
        self.anim.insert(id, v);
        v
    }
    pub fn start(&mut self, id: u64, from: f32) {
        self.anim.insert(id, from);
    }
    /// Evenly towards `to`, a whole way in `secs`.
    pub fn ramp(&mut self, id: u64, to: f32, secs: f32) -> f32 {
        let v = self.anim.entry(id).or_insert(to);
        let step = self.dt / secs;
        *v = if (to - *v).abs() <= step { to } else { *v + step.copysign(to - *v) };
        self.busy |= *v != to;
        *v
    }
    /// How far the newest `what` has come in, from 0 to 1. The first one is simply there.
    pub fn fresh(&mut self, id: u64, what: u64, secs: f32) -> f32 {
        let e = self.news.entry(id).or_insert((what, 1.0));
        if e.0 != what {
            *e = (what, 0.0);
        }
        e.1 = (e.1 + self.dt / secs).min(1.0);
        self.busy |= e.1 < 1.0;
        motion::ease(e.1)
    }
    /// Start laying out a page. Rows only move while it stays the same page.
    pub fn flow(&mut self, page: u64) {
        self.settled = self.page == page;
        if !self.settled {
            self.page = page;
            self.flow.clear();
        }
        self.round = self.round.wrapping_add(1);
    }
    /// Something belongs at `to`. Returns where it is by now, and how visible. New things wait until there is room.
    pub fn glide(&mut self, mut id: u64, to: f32) -> (f32, f32) {
        // Two things with one name are still two things.
        while self.flow.get(&id).is_some_and(|e| e.round == self.round) {
            id = id.rotate_left(7) ^ 0x9E37_79B9;
        }
        let e = self.flow.entry(id).or_insert(Row { to, off: 0.0, seen: if self.settled { -0.35 } else { 1.0 }, round: 0, left: None });
        if (e.to - to).abs() > 0.01 {
            e.off += e.to - to;
            e.to = to;
        }
        e.off *= (-self.dt * 20.0).exp();
        if e.off.abs() < 0.4 {
            e.off = 0.0;
        }
        e.seen = (e.seen + self.dt / motion::CONTENT_IN).min(1.0);
        e.round = self.round;
        self.busy |= e.off != 0.0 || e.seen < 1.0;
        (to + e.off, motion::ease(e.seen))
    }
    /// What to show of a row for a moment once it's gone: two lines, `inset` from its left.
    pub fn leaves(&mut self, id: u64, title: &str, about: &str, a: R, inset: f32) {
        if let Some(e) = self.flow.get_mut(&id) {
            match &mut e.left {
                Some(l) if l.0 == title && l.1 == about => (l.2, l.3) = (a, inset),
                l => *l = Some((title.into(), about.into(), a, inset)),
            }
        }
    }
    fn on(&mut self, x: &Smooth, id: u64, to: f32, s: Spring) -> f32 {
        let (w, z) = x.on(s);
        self.spring(id, to, w, z)
    }
    /// How strongly icons of a row grow. Many ask in one frame, so it moves on by the clock.
    fn lens(&mut self, row: u64, to: f32) -> f32 {
        let (old, v) = (self.lens.0, self.lens.1);
        if to > 0.0 || old == row {
            self.lens.0 = row;
            if !self.lens.2 {
                let v = if old == row { v } else { 0.0 };
                self.lens.1 = v + (to - v).clamp(-self.dt / motion::POPOVER, self.dt / motion::POPOVER);
                self.lens.2 = true;
            }
            self.busy |= self.lens.1 != to;
            return motion::ease(self.lens.1);
        }
        0.0
    }
    /// Let an icon jump.
    pub fn leap(&mut self, id: u64) {
        self.hop = Some((id, Instant::now()));
    }
    /// Put the highlight on a control. Returns where to draw it, how round, and how visible it is.
    pub fn hot(&mut self, x: &Smooth, kind: u64, a: R, rad: f32, down: bool) -> (R, f32, f32) {
        let to = [a.x, a.y, a.w, a.h];
        if self.hot.as_ref().is_none_or(|h| h.kind != kind) {
            self.hot = Some(Hot { kind, at: to.map(Moving::at), rad, press: Moving::default(), shown: 0.0, left: 0.0, fresh: true });
        }
        let (h, dt) = (self.hot.as_mut().unwrap(), self.dt);
        let mut busy = false;
        for (m, to) in h.at.iter_mut().zip(to) {
            busy |= m.go(to, FEEDBACK, dt, 0.05);
        }
        busy |= h.press.go(down as u8 as f32, x.on(if down { FEEDBACK } else { BOUNCE }), dt, 0.01);
        h.shown = (h.shown + dt / 0.09).min(1.0);
        self.busy |= busy || h.shown < 1.0;
        (h.left, h.fresh, h.rad) = (0.0, true, rad);
        h.draw()
    }
    /// Nothing is under the pointer any more: the highlight waits a moment, then fades.
    fn cool(&mut self) -> Option<(R, f32, f32)> {
        let h = self.hot.as_mut()?;
        if h.fresh {
            return None;
        }
        h.left += self.dt;
        if h.left > 0.045 {
            h.shown -= self.dt / 0.09;
        }
        self.busy = true;
        if h.shown <= 0.0 {
            self.hot = None;
            return None;
        }
        Some(h.draw())
    }
    /// Forget per-page state when switching pages.
    pub fn forget(&mut self) {
        self.scroll = 0.0;
        self.focus = 0;
        self.menu = None;
        self.lines.clear();
        self.words.clear();
        self.recording = 0;
        self.edit.id = 0;
    }
    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }
    pub fn recording(&self) -> bool {
        self.recording != 0
    }
    /// Escape should close the menu or leave the field before it closes the window.
    pub fn wants_escape(&self) -> bool {
        self.menu.is_some() || self.edit.id != 0 || self.recording != 0
    }
}

pub fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3)) | 1
}
// Separate animation channels for one control.
const HOVER: u64 = 0xA1 << 40;
const DOWN: u64 = 0xA2 << 40;
const ON: u64 = 0xA3 << 40;
const OPEN: u64 = 0xA4 << 40;
const EASE: f32 = 130.0;

#[derive(Clone, Copy, Default)]
pub struct Resp {
    pub hover: bool,
    pub down: bool,
    pub clicked: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Normal,
    Danger,
}

pub struct Ui<'a> {
    pub s: &'a Surface,
    pub t: &'a Theme,
    pub m: &'a mut Mem,
    pub i: &'a mut Input,
    /// Where the mouse counts; narrowed inside scroll areas.
    pub live: R,
    /// A dropdown is open, so nothing underneath reacts.
    pub blocked: bool,
}

impl<'a> Ui<'a> {
    pub fn new(s: &'a Surface, t: &'a Theme, m: &'a mut Mem, i: &'a mut Input) -> Ui<'a> {
        let now = Instant::now();
        // After an idle pause, don't let the first step jump to the end.
        m.dt = m.last.map_or(0.016, |l| (now - l).as_secs_f32()).min(0.034);
        m.last = Some(now);
        m.dt = if t.still { 1000.0 } else { m.dt * t.sm.map_or(1.0, |x| x.speed) };
        (m.busy, m.wake, m.tip) = (false, None, None);
        m.lens.2 = false;
        if let Some(h) = &mut m.hot {
            h.fresh = false;
        }
        let order = std::mem::take(&mut m.order);
        if i.pressed {
            m.keyboard = false;
        }
        if m.menu.is_none()
            && m.recording == 0
            && !order.is_empty()
            && let Some(p) = i.keys.iter().position(|k| k.0 == VK_TAB.0)
        {
            let back = i.keys.remove(p).2;
            let n = order.len();
            let at = match (order.iter().position(|&x| x == m.focus), back) {
                (None, false) => 0,
                (None, true) => n - 1,
                (Some(a), false) => (a + 1) % n,
                (Some(a), true) => (a + n - 1) % n,
            };
            (m.focus, m.keyboard, m.edit.id) = (order[at], true, 0);
        }
        let (w, h) = s.size();
        let blocked = m.menu.is_some();
        Ui { s, t, m, i, live: r(0.0, 0.0, w, h), blocked }
    }

    pub fn over(&self, a: R) -> bool {
        let (x, y) = (self.i.x, self.i.y);
        !self.blocked && self.i.inside && a.has(x, y) && self.live.has(x, y)
    }
    pub fn act(&mut self, id: u64, a: R) -> Resp {
        // Filtered out by a search.
        if a.x < -5000.0 {
            return Resp::default();
        }
        self.m.order.push(id);
        let hover = self.over(a);
        if hover && self.i.pressed {
            self.m.active = id;
            self.m.focus = id;
            self.m.bloom = Some((id, self.i.x, self.i.y, Instant::now()));
        }
        let mut clicked = false;
        if self.m.active == id && self.i.released {
            clicked = hover;
            self.m.active = 0;
        }
        if self.focused(id)
            && !self.blocked
            && self.m.recording == 0
            && self.m.edit.id == 0
            && (self.i.take(VK_RETURN) || self.i.take(VK_SPACE))
        {
            clicked = true;
        }
        Resp { hover, down: self.m.active == id, clicked }
    }
    /// Is a control holding the mouse, or a menu open?
    pub fn taken(&self) -> bool {
        self.blocked || self.m.active != 0
    }
    /// A short label that shows up once the mouse rests on something.
    pub fn tip(&mut self, key: &str, text: &str, a: R, hover: bool) {
        let id = hash(key);
        if !hover || self.i.pressed || self.m.active != 0 {
            if self.m.rest.is_some_and(|r| r.0 == id) {
                self.m.rest = None;
            }
            return;
        }
        if self.m.rest.is_none_or(|r| r.0 != id) {
            self.m.rest = Some((id, Instant::now()));
        }
        let left = 450u128.saturating_sub(self.m.rest.unwrap().1.elapsed().as_millis());
        if left == 0 {
            self.m.tip = Some((text.into(), a));
        } else {
            self.m.wake = Some(left as u32 + 10);
        }
    }
    /// A toolbar button that can stay on. `icon` draws the picture in the given square.
    pub fn tool(&mut self, key: &str, tip: &str, on: bool, enabled: bool, a: R, icon: impl Fn(&Surface, R, Rgba)) -> bool {
        let id = hash(key);
        let p = if enabled { self.act(id, a.inset(-1.0)) } else { Resp::default() };
        let k = self.m.ease(id ^ ON, on as u8 as f32, 120.0);
        let (t, s) = (*self.t, self.s);
        let rad = self.rad(a, 12.0);
        self.shade(id, "tool", p, a, rad);
        match t.sm {
            // One mark that glides from tool to tool.
            Some(x) if on => {
                let row = hash("toolmark") ^ a.y.to_bits() as u64;
                let mark = r(self.m.on(&x, row, a.x, FOLLOW), a.y, a.w, a.h);
                s.fill(mark, rad, t.accent.alpha(0.2));
                s.stroke(mark, rad, t.accent.alpha(t.k), 2.0);
            }
            Some(_) => {}
            None => s.fill(a, rad, t.accent.alpha(0.2 * k)),
        }
        self.glow(id, a, rad, t.text.alpha(0.12));
        let col = if enabled { t.text.mix(t.accent_text, k) } else { t.text.alpha(0.32) };
        if p.clicked {
            self.jump(id);
        }
        self.alive(id, a, enabled, |s| icon(s, a, col));
        self.ring(id, a, rad);
        self.tip(key, tip, a, p.hover);
        p.clicked
    }
    fn jump(&mut self, id: u64) {
        if self.t.sm.is_some_and(|x| x.hop) {
            self.m.leap(id);
        }
    }
    /// Draw an icon that grows as the pointer comes near, and that may be jumping.
    pub fn alive(&mut self, id: u64, a: R, grows: bool, draw: impl FnOnce(&Surface)) {
        let Some(x) = self.t.sm else { return draw(self.s) };
        let mut big = 1.0;
        if x.growth > 1.0 && grows {
            let (px, py) = (self.i.x, self.i.y);
            let row = hash("lens") ^ a.y.to_bits() as u64;
            let here = !self.blocked && self.i.inside && py >= a.y && py < a.bottom() && self.live.has(px, py);
            let near = (1.0 - (px - a.mid().0).abs() / 70.0).max(0.0);
            // The whole row shares one strength, moved on by whoever is close enough to show it.
            if near > 0.0 {
                let on = if here { 1.0 } else { 0.0 };
                let k = self.m.lens(row, on);
                big += k * (x.growth - 1.0) * near * near * (3.0 - 2.0 * near);
            }
        }
        let (mut up, mut wide, mut high) = (0.0, 1.0, 1.0);
        if let Some((_, since)) = self.m.hop.filter(|h| h.0 == id) {
            // A smaller jump takes less time.
            let k = since.elapsed().as_secs_f32() * x.speed / 0.42;
            if k < 1.0 && x.hop {
                (up, wide, high) = motion::hop(k);
                self.m.busy = true;
            } else {
                self.m.hop = None;
            }
        }
        if (big, up, wide, high) == (1.0, 0.0, 1.0, 1.0) {
            return draw(self.s);
        }
        self.s.posed(a, (big * wide, big * high), -9.0 * up);
        draw(self.s);
        self.s.unzoomed();
    }
    /// One line of text. With the smooth look a line that doesn't fit passes by.
    pub fn line(&mut self, key: u64, text: &str, a: R, style: Ts, c: Rgba) {
        const GAP: f32 = 36.0;
        const SOFT: f32 = 8.0;
        const REST: f32 = 3.0;
        let runs = self.t.sm.is_some_and(|x| x.marquee);
        let full = if runs { self.s.measure(text, style, 9000.0).0 } else { 0.0 };
        if full <= a.w {
            self.m.lines.remove(&key);
            return self.s.text(text, a, style, c);
        }
        let run = self.m.lines.entry(key).or_insert((Instant::now(), 0));
        if run.1 != hash(text) {
            *run = (Instant::now(), hash(text));
        }
        let (one, t) = (full + GAP, run.0.elapsed().as_secs_f32());
        let t = t % (REST + one / 32.0) - REST;
        if t < 0.0 {
            let ms = (-t * 1000.0) as u32 + 5;
            self.m.wake = Some(self.m.wake.map_or(ms, |w| w.min(ms)));
        } else {
            self.m.busy = true;
        }
        let at = a.x - t.max(0.0) * 32.0;
        self.s.soft(r(a.x - SOFT, a.y, a.w + SOFT, a.h), 1.0, true, (SOFT, a.w * 0.1));
        self.s.text(text, r(at, a.y, full + 4.0, a.h), style, c);
        self.s.text(text, r(at + one, a.y, full + 4.0, a.h), style, c);
        self.s.unveil();
    }
    /// Words that may change: the old ones make room for the new ones.
    pub fn label(&mut self, key: u64, text: &str, a: R, style: Ts, c: Rgba) {
        let e = self.m.words.entry(key).or_insert_with(|| Words { now: text.into(), was: String::new(), t: 1.0 });
        if e.now != text {
            (e.was, e.t) = (std::mem::replace(&mut e.now, text.into()), 0.0);
        }
        if e.t >= 1.0 {
            return self.s.text(text, a, style, c);
        }
        e.t += self.m.dt / 0.2;
        let k = motion::ease(e.t);
        self.m.busy = true;
        let by = 0.5 * a.h * self.t.k;
        self.s.clip(a);
        self.s.text(&e.was, r(a.x, a.y - by * k, a.w, a.h), style, c.fade((1.0 - 2.0 * e.t).max(0.0)));
        self.s.text(text, r(a.x, a.y + by * (1.0 - k), a.w, a.h), style, c.fade(k));
        self.s.unclip();
    }
    /// Draw what comes next as a sheet that is only partly there. True if `lift` has to follow.
    pub fn sheet(&mut self, a: R, k: f32) -> bool {
        if k < 1.0 {
            self.s.veil(a, k);
        }
        k < 1.0
    }
    /// Rows that went away since the last frame fade out where they were.
    pub fn leave_rows(&mut self, scroll: f32, show: bool) {
        let (round, dt, mut busy) = (self.m.round, self.m.dt, false);
        let (s, t) = (self.s, self.t);
        self.m.flow.retain(|_, e| {
            if e.round == round {
                return true;
            }
            e.seen -= dt / motion::LEAVE;
            let Some((title, about, a, inset)) = e.left.as_ref().filter(|_| show && e.seen > 0.0) else { return false };
            let (a, k) = (r(a.x, e.to - scroll, a.w, a.h), e.seen);
            s.fill(a, t.rad(0.0, 14.0), t.panel.fade(t.k * k));
            let w = a.w - inset - 16.0;
            let th = s.measure(title, BODY.wrap(), w).1;
            let ah = if about.is_empty() { 0.0 } else { s.measure(about, CAPTION.wrap(), w).1 + 2.0 };
            let y = a.y + (a.h - th - ah) / 2.0;
            s.text(title, r(a.x + inset, y, w, th), BODY.wrap(), t.text.fade(k));
            s.text(about, r(a.x + inset, y + th + 2.0, w, ah), CAPTION.wrap(), t.text2.fade(k));
            busy = true;
            true
        });
        self.m.busy |= busy;
    }
    /// Corner radius of a control: the usual one, or a rounder one in the smooth look.
    fn rad(&self, a: R, smooth: f32) -> f32 {
        self.t.rad(5.0, smooth.min(a.h / 2.0))
    }
    /// In the smooth look a press lights up the control from where the pointer is.
    fn glow(&mut self, id: u64, a: R, rad: f32, c: Rgba) {
        if let (Some(x), Some((which, px, py, since))) = (&self.t.sm, self.m.bloom)
            && which == id
        {
            let k = since.elapsed().as_secs_f32() / motion::BLOOM * x.speed;
            if k < 1.0 && !x.still {
                self.s.bloom(a, rad, (px, py), k, c);
                self.m.busy = true;
            } else {
                self.m.bloom = None;
            }
        }
    }
    pub fn focused(&self, id: u64) -> bool {
        self.m.keyboard && self.m.focus == id
    }
    pub fn ring(&self, id: u64, a: R, rad: f32) {
        if self.focused(id) {
            let o = r(a.x - 3.0, a.y - 3.0, a.w + 6.0, a.h + 6.0);
            self.s.stroke(o, rad + 3.0, self.t.text, 2.0);
        }
    }
    fn hover(&mut self, id: u64, p: Resp) -> (f32, f32) {
        let h = self.m.ease(id ^ HOVER, p.hover as u8 as f32, EASE);
        let to = p.down as u8 as f32;
        // In the smooth look it springs back a little too far.
        let d = match self.t.sm {
            Some(x) => self.m.on(&x, id ^ DOWN, to, if p.down { FEEDBACK } else { BOUNCE }),
            None => self.m.ease(id ^ DOWN, to, 70.0),
        };
        (h, d)
    }
    /// The highlight behind something without a background of its own. Neighbours of one `kind` share it.
    fn shade(&mut self, id: u64, kind: &str, p: Resp, a: R, rad: f32) {
        if let Some(x) = self.t.sm {
            if p.hover || p.down {
                let kind = hash(kind) ^ if kind == "nav" { 0 } else { (a.y.to_bits() as u64) << 20 };
                let (at, rad, k) = self.m.hot(&x, kind, a, rad, p.down);
                self.s.fill(at, rad, self.t.hover.fade(k));
            }
            return;
        }
        let (h, d) = self.hover(id, p);
        self.s.fill(a, rad, self.t.hover.fade(h * (1.0 - 0.4 * d)));
    }

    pub fn button(&mut self, key: &str, label: &str, a: R, kind: Kind) -> bool {
        let id = hash(key);
        let p = self.act(id, a);
        let (h, d) = self.hover(id, p);
        let (t, s) = (*self.t, self.s);
        // Give a little under the press.
        let a = a.inset(t.between(0.9, 1.6) * d);
        let rad = self.rad(a, 14.0);
        match kind {
            Kind::Primary => {
                s.fill(a, rad, self.accent(h, d));
                self.glow(id, a, rad, t.on_accent.alpha(0.18));
                self.label(id, label, a, STRONG.center(), t.on_accent);
            }
            _ => {
                let (fill, edge) = t.button();
                s.fill(a, rad, fill.mix(t.text, 0.07 * h * (1.0 - 0.6 * d)));
                s.stroke(a, rad, edge, 1.0);
                self.glow(id, a, rad, t.text.alpha(0.12));
                self.label(id, label, a, BODY.center(), if kind == Kind::Danger { t.danger } else { t.text });
            }
        }
        self.ring(id, a, rad);
        p.clicked
    }
    /// Lighten or darken away from the label so it never loses contrast.
    fn accent(&self, h: f32, d: f32) -> Rgba {
        let away = if self.t.on_accent.luma() > 0.5 { Rgba::hex(0) } else { Rgba::hex(0xFFFFFF) };
        self.t.accent.mix(away, 0.10 * h + 0.08 * d.clamp(0.0, 1.0))
    }
    /// A main action with a smaller one attached, drawn as one shape.
    pub fn split(&mut self, key: &str, label: &str, a: R, more: f32) -> (bool, bool) {
        let (main, side) = (r(a.x, a.y, a.w - more, a.h), r(a.right() - more, a.y, more, a.h));
        let (m, e) = (hash(key), hash(key) ^ ON);
        let (pm, pe) = (self.act(m, main), self.act(e, side));
        let ((mh, md), (eh, ed)) = (self.hover(m, pm), self.hover(e, pe));
        let (t, s) = (*self.t, self.s);
        let rad = self.rad(a, 14.0);
        for (part, h, d) in [(main, mh, md), (side, eh, ed)] {
            s.clip(part);
            s.fill(a, rad, self.accent(h, d));
            s.unclip();
        }
        s.clip(main);
        self.glow(m, a, rad, t.on_accent.alpha(0.18));
        s.unclip();
        s.fill(r(side.x - 0.5, a.y + 7.0, 1.0, a.h - 14.0), 0.0, t.on_accent.alpha(0.3));
        s.text(label, main, STRONG.center(), t.on_accent);
        s.icon(glyph::DOWN, r(side.x, side.y + ed, side.w - 1.0, side.h), 10.0, t.on_accent);
        self.ring(m, main, rad);
        self.ring(e, side, rad);
        (pm.clicked, pe.clicked)
    }
    pub fn icon_button(&mut self, key: &str, g: char, a: R, c: Rgba) -> Resp {
        let id = hash(key);
        // Reach into the gap so neighbours meet without dead space.
        let p = self.act(id, a.inset(-1.0));
        let rad = self.rad(a, 100.0);
        self.shade(id, "icon", p, a, rad);
        self.glow(id, a, rad, self.t.text.alpha(0.12));
        if p.clicked {
            self.jump(id);
        }
        // Another icon, such as the check mark after copying, grows into its place.
        let k = self.m.fresh(id, g as u64, 0.16);
        self.alive(id, a, true, |s| s.icon(g, a, if p.down { 14.0 } else { 15.0 } * (0.55 + 0.45 * k), c.fade(k)));
        self.ring(id, a, rad);
        p
    }
    pub fn toggle(&mut self, key: &str, on: &mut bool, a: R) -> bool {
        let id = hash(key);
        let p = self.act(id, a);
        if p.clicked {
            *on = !*on;
        }
        let to = *on as u8 as f32;
        let k = match self.t.sm {
            Some(x) if x.springy => self.m.spring(id ^ ON, to, 25.0, 0.62),
            _ => self.m.ease(id ^ ON, to, 160.0),
        };
        let (h, d) = self.hover(id, p);
        let (t, s) = (*self.t, self.s);
        // Outlined and slim, or filled with a bigger knob.
        let (w, high) = (t.between(40.0, 42.0), t.between(20.0, 24.0));
        let b = r(a.right() - w, a.y + (a.h - high) / 2.0, w, high);
        let (round, c) = (high / 2.0, k.clamp(0.0, 1.0));
        s.fill(b, round, t.pick(t.raised, |x| x.track).mix(t.accent, c).mix(t.text, 0.05 * h * t.k));
        if c < 0.99 && t.k < 1.0 {
            s.stroke(b, round, t.text2.fade((1.0 - c) * (1.0 - t.k)), 1.0);
        }
        self.glow(id, b, round, t.text.alpha(0.12));
        // Swings a little past its place, and gets longer under the press.
        let (rad, long) = (t.between(6.0 + h * 0.8, 8.5), d.max(0.0) * 3.0);
        let cx = (b.x + round + k * (w - high)).clamp(b.x + rad + 1.5, b.right() - rad - 1.5);
        let knob = r(cx - rad - long * c, b.mid().1 - rad, 2.0 * rad + long, 2.0 * rad);
        let off = t.pick(t.text2, |_| if t.dark { t.text } else { Rgba::hex(0xFFFFFF) });
        s.fill(knob, rad, off.mix(t.on_accent, c));
        self.ring(id, b, round);
        p.clicked
    }
    /// Returns true while the value changes. `step` is also the arrow-key step.
    #[allow(clippy::too_many_arguments)]
    pub fn slider(&mut self, key: &str, v: &mut f32, lo: f32, hi: f32, step: f32, label: &str, a: R) -> bool {
        let id = hash(key);
        let p = self.act(id, a);
        // The smooth look fills a thick bar instead of moving a knob along a line.
        let high = self.t.between(4.0, 26.0);
        let bar = r(a.x + 72.0, a.y + (a.h - high) / 2.0, a.w - self.t.between(82.0, 72.0), high);
        let end = 13.0 * self.t.k;
        let track = r(bar.x + end, bar.y, bar.w - 2.0 * end, high);
        let old = *v;
        if p.down {
            *v = lo + ((self.i.x - track.x) / track.w).clamp(0.0, 1.0) * (hi - lo);
        }
        if self.focused(id) && !self.blocked {
            if self.i.take(VK_LEFT) || self.i.take(VK_DOWN) {
                *v -= step;
            }
            if self.i.take(VK_RIGHT) || self.i.take(VK_UP) {
                *v += step;
            }
        }
        *v = ((*v / step).round() * step).clamp(lo, hi);
        let k = self.m.ease(id ^ ON, (*v - lo) / (hi - lo), 60.0);
        let (h, _) = self.hover(id, Resp { hover: p.hover || p.down, ..p });
        let (t, s) = (*self.t, self.s);
        s.text(label, r(a.x, a.y, 60.0, a.h), BODY.right(), t.text2);
        let rad = t.rad(2.0, 13.0);
        s.fill(bar, rad, t.pick(t.text.alpha(0.22), |x| x.track.mix(t.text, 0.05 * h)));
        s.fill(r(bar.x, bar.y, 2.0 * end + track.w * k, high), rad, t.accent);
        if t.k == 1.0 {
            self.ring(id, bar, rad);
            return *v != old;
        }
        // The knob sinks into the bar on the way to the smooth look.
        let (cx, cy, k) = (track.x + track.w * k, bar.mid().1, 1.0 - t.k);
        s.circle(cx, cy, 10.0 * k, t.bg.mix(t.text, 0.22).fade(k));
        s.circle(cx, cy, 9.0 * k, t.raised.alpha(k));
        s.circle(cx, cy, (5.0 + h * 1.5) * k, t.accent);
        self.ring(id, r(cx - 10.0, cy - 10.0, 20.0, 20.0), 10.0);
        *v != old
    }
    pub fn dropdown(&mut self, key: &str, items: &[String], sel: &mut usize, a: R) -> bool {
        let id = hash(key);
        let p = self.act(id, a);
        if p.clicked {
            self.m.menu = Some(Menu { id, at: a, items: items.to_vec(), sel: *sel, hover: *sel, top: *sel as f32 - 5.0 });
            self.m.start(id ^ OPEN, 0.0);
            self.m.busy = true;
            // The click that opens the list must not pick from it or close it as well.
            (self.i.pressed, self.i.released) = (false, false);
        }
        let (h, _) = self.hover(id, p);
        let (t, s) = (*self.t, self.s);
        let (rad, (fill, edge)) = (self.rad(a, 14.0), t.button());
        s.fill(a, rad, fill.mix(t.text, 0.07 * h));
        s.stroke(a, rad, edge, 1.0);
        self.glow(id, a, rad, t.text.alpha(0.12));
        self.label(id, items.get(*sel).map_or("", |x| x), r(a.x + 11.0, a.y, a.w - 40.0, a.h), BODY, t.text);
        s.icon(glyph::DOWN, r(a.right() - 30.0, a.y, 22.0, a.h), 11.0, t.text2);
        self.ring(id, a, rad);
        let old = *sel;
        if self.focused(id) && !self.blocked {
            if self.i.take(VK_DOWN) {
                *sel = (*sel + 1).min(items.len().saturating_sub(1));
            }
            if self.i.take(VK_UP) {
                *sel = sel.saturating_sub(1);
            }
        }
        if let Some((i, n)) = self.m.picked
            && i == id
        {
            self.m.picked = None;
            *sel = n;
        }
        *sel != old
    }
    /// How wide `segments` would be, if these few words fit side by side.
    pub fn segments_width(&self, items: &[String]) -> Option<f32> {
        self.t.sm?;
        let w = items.iter().map(|i| self.s.measure(i, BODY, 400.0).0 + 26.0).sum::<f32>() + 6.0;
        (items.len() <= 5 && w <= 330.0).then_some(w)
    }
    /// A few choices next to each other, with a mark that glides to the chosen one.
    pub fn segments(&mut self, key: &str, items: &[String], sel: &mut usize, a: R) -> bool {
        let id = hash(key);
        let (t, s) = (*self.t, self.s);
        let Some(x) = t.sm else { return false };
        let old = *sel;
        let p = self.act(id, a);
        let rad = t.rad(5.0, 12.0);
        s.fill(a, rad, t.pick(t.button().0, |x| x.well));
        if t.k < 1.0 {
            // It was a closed list a moment ago, or is about to be one.
            s.stroke(a, rad, t.button().1.fade(1.0 - t.k), 1.0);
            s.icon(glyph::DOWN, r(a.right() - 30.0, a.y, 22.0, a.h), 11.0, t.text2.fade(1.0 - t.k));
        }
        let mut cells = vec![];
        let mut at = a.x + 3.0;
        for i in items {
            let w = s.measure(i, BODY, 400.0).0 + 26.0;
            cells.push(r(at, a.y + 3.0, w, a.h - 6.0));
            at += w;
        }
        if p.clicked && p.hover && let Some(n) = cells.iter().position(|c| self.i.x < c.right()) {
            *sel = n;
        }
        if self.focused(id) && !self.blocked {
            if self.i.take(VK_LEFT) {
                *sel = sel.saturating_sub(1);
            }
            if self.i.take(VK_RIGHT) {
                *sel = (*sel + 1).min(items.len() - 1);
            }
        }
        let Some(c) = cells.get(*sel) else { return false };
        let z = if x.springy { 0.78 } else { 1.0 };
        // Measured from the control, so that scrolling doesn't set it off.
        let left = a.x + self.m.spring(id ^ ON, c.x - a.x, 22.0, z);
        let wide = self.m.spring(id ^ OPEN, c.w, 22.0, z);
        let mark = r(left.clamp(a.x + 1.0, a.right() - 12.0), c.y, wide.max(8.0), c.h);
        s.fill(mark, (rad - 3.0).max(0.0), x.lifted.fade(t.k));
        for (n, (i, c)) in items.iter().zip(&cells).enumerate() {
            let over = p.hover && c.has(self.i.x, self.i.y);
            if n == *sel {
                // Its words travel between the start of the list and their own place.
                let from = a.x - 2.0;
                s.text(i, r(from + (c.x - from) * t.k, c.y, c.w, c.h), BODY.center(), t.text);
            } else {
                s.text(i, *c, BODY.center(), if over { t.text } else { t.text2 }.fade((t.k * 4.0 - 3.0).max(0.0)));
            }
        }
        self.ring(id, a, rad);
        *sel != old
    }
    /// One-line text field. Returns true when the text changed.
    pub fn field(&mut self, key: &str, text: &mut String, hint: &str, secret: bool, a: R) -> bool {
        let id = hash(key);
        let p = self.act(id, a);
        let len = text.chars().count();
        if self.m.focus == id && self.m.edit.id != id && (p.down || p.clicked || self.m.keyboard) {
            self.m.edit = Edit { id, caret: len, all: len > 0, draft: None, since: None };
        } else if self.m.focus != id && self.m.edit.id == id {
            self.m.edit.id = 0;
        }
        let on = self.m.edit.id == id;
        let changed = on && self.type_into(text, secret);
        let (t, s) = (*self.t, self.s);
        let rad = self.rad(a, 14.0);
        let edge = t.pick(t.edge, |_| t.edge.alpha(0.0));
        s.fill(a, rad, t.pick(if on { t.bg } else { t.raised }, |x| x.well));
        s.stroke(a, rad, if on { t.accent } else { edge }, if on { 2.0 } else { 1.0 });
        let inner = r(a.x + 11.0, a.y, a.w - 22.0, a.h);
        let mut lit = true;
        if let (true, Some(x)) = (on, &t.sm)
            && !x.still
        {
            let e = &mut self.m.edit;
            let since = if changed { e.since.insert(Instant::now()) } else { e.since.get_or_insert_with(Instant::now) };
            let ms = since.elapsed().as_millis() as u32 % 1060;
            lit = ms < 530;
            let next = 530 - ms % 530 + 5;
            self.m.wake = Some(self.m.wake.map_or(next, |w| w.min(next)));
        }
        let caret = |x: f32| {
            if lit {
                s.fill(r(x, a.y + 8.0, t.between(1.5, 1.6), a.h - 16.0), 0.0, t.pick(t.text, |_| t.accent))
            }
        };
        s.clip(inner);
        if text.is_empty() {
            s.text(hint, inner, BODY, t.text2);
            if on {
                caret(inner.x);
            }
        } else {
            let shown = if secret { "\u{2022}".repeat(text.chars().count()) } else { text.clone() };
            if on {
                let before: String = shown.chars().take(self.m.edit.caret).collect();
                let cx = s.measure(&before, BODY, 9000.0).0;
                let full = s.measure(&shown, BODY, 9000.0).0;
                let x = inner.x - (cx - inner.w + 4.0).max(0.0);
                if self.m.edit.all {
                    s.fill(r(x, a.y + 6.0, full, a.h - 12.0), 2.0, t.accent.alpha(0.35));
                }
                s.text(&shown, r(x, a.y, full + 20.0, a.h), BODY, t.text);
                caret(x + cx);
            } else {
                s.text(&shown, inner, BODY, t.text);
            }
        }
        s.unclip();
        changed
    }
    /// What a field shows while its text can't be stored yet.
    pub fn draft(&self, key: &str, value: &str) -> String {
        let e = &self.m.edit;
        e.draft.clone().filter(|_| e.id == hash(key)).unwrap_or_else(|| value.into())
    }
    pub fn keep_draft(&mut self, text: String) {
        self.m.edit.draft = Some(text);
    }
    fn type_into(&mut self, text: &mut String, secret: bool) -> bool {
        let mut ch: Vec<char> = text.chars().collect();
        let (mut at, mut all) = (self.m.edit.caret.min(ch.len()), self.m.edit.all);
        let mut typed = String::new();
        for (k, ctrl, _) in std::mem::take(&mut self.i.keys) {
            match VIRTUAL_KEY(k) {
                VK_LEFT => (at, all) = (if all { 0 } else { at.saturating_sub(1) }, false),
                VK_RIGHT => (at, all) = (if all { ch.len() } else { (at + 1).min(ch.len()) }, false),
                VK_HOME => (at, all) = (0, false),
                VK_END => (at, all) = (ch.len(), false),
                VK_DELETE | VK_BACK if all => {
                    ch.clear();
                    (at, all) = (0, false);
                }
                VK_BACK if at > 0 => {
                    at -= 1;
                    ch.remove(at);
                }
                VK_DELETE if at < ch.len() => {
                    ch.remove(at);
                }
                VK_A if ctrl => all = !ch.is_empty(),
                VK_C if ctrl && all && !secret => drop(crate::clip::set_text(text)),
                VK_V if ctrl => typed.push_str(crate::clip::get_text().unwrap_or_default().trim()),
                VK_ESCAPE | VK_RETURN => (self.m.focus, self.m.edit.id) = (0, 0),
                _ => {}
            }
        }
        typed.push_str(&std::mem::take(&mut self.i.chars));
        for c in typed.chars().filter(|c| !c.is_control()) {
            if all {
                ch.clear();
                (at, all) = (0, false);
            }
            if ch.len() < 500 {
                ch.insert(at, c);
                at += 1;
            }
        }
        (self.m.edit.caret, self.m.edit.all) = (at, all);
        let new: String = ch.into_iter().collect();
        let changed = new != *text;
        *text = new;
        changed
    }
    pub fn hotkey(&mut self, key: &str, v: &mut Hotkey, a: R) -> bool {
        let id = hash(key);
        // Room for the clear button, but only when there is something to clear.
        let b = if v.vk != 0 && self.m.recording != id { r(a.x, a.y, a.w - 36.0, a.h) } else { a };
        let p = self.act(id, b);
        let mut changed = false;
        if self.m.recording == id {
            if let Some(k) = self.i.hotkey.take() {
                if k.vk != 0 {
                    *v = k;
                    changed = true;
                }
                self.m.recording = 0;
            } else if self.i.pressed && !p.hover {
                self.m.recording = 0;
            }
        } else if p.clicked {
            self.m.recording = id;
            self.i.hotkey = None;
        }
        let rec = self.m.recording == id;
        if v.vk != 0 && !rec {
            let c = self.t.text2;
            if self.icon_button(&format!("{key}x"), glyph::CLOSE, r(a.right() - 30.0, a.y, 30.0, a.h), c).clicked {
                *v = Hotkey::default();
                changed = true;
            }
        }
        let (h, _) = self.hover(id, p);
        let (t, s) = (*self.t, self.s);
        let (rad, (fill, edge)) = (self.rad(b, 14.0), t.button());
        s.fill(b, rad, fill.mix(t.text, 0.07 * h));
        s.stroke(b, rad, if rec { t.accent } else { edge }, if rec { 2.0 } else { 1.0 });
        let label = match (rec, v.vk) {
            (true, _) => "Press keys, Esc to cancel".to_string(),
            (_, 0) => "Not set".to_string(),
            _ => crate::hotkeys::name(*v),
        };
        s.text(&label, b, BODY.center(), if rec || v.vk == 0 { t.text2 } else { t.text });
        self.ring(id, b, rad);
        changed
    }
    pub fn swatch(&mut self, key: &str, c: Rgba, on: bool, a: R) -> bool {
        let id = hash(key);
        let p = self.act(id, a);
        let (x, y) = a.mid();
        let (h, _) = self.hover(id, p);
        let k = self.m.ease(id ^ ON, on as u8 as f32, 160.0);
        self.s.circle(x, y, 10.0 + h, c);
        if k > 0.01 {
            self.s.stroke(r(x - 14.0, y - 14.0, 28.0, 28.0), 14.0, self.t.text.fade(k), 2.0);
        }
        self.ring(id, r(x - 12.0, y - 12.0, 24.0, 24.0), 12.0);
        p.clicked
    }
    pub fn nav(&mut self, key: &str, g: char, label: &str, on: bool, a: R) -> bool {
        let id = hash(key);
        let p = self.act(id, a);
        let k = self.m.ease(id ^ ON, on as u8 as f32, 160.0);
        let (t, s) = (*self.t, self.s);
        let rad = self.rad(a, 12.0);
        self.shade(id, "nav", p, a, rad);
        if t.k < 1.0 {
            s.fill(a, rad, t.accent.alpha(0.16 * k * (1.0 - t.k)));
        }
        match t.sm {
            // One outline that glides from page to page.
            Some(x) if on => {
                let y = self.m.spring(hash("navmark"), a.y, 22.0, if x.springy { 0.82 } else { 1.0 });
                let mark = r(a.x, y, a.w, a.h);
                s.fill(mark, rad, t.panel.fade(t.k));
                s.stroke(mark, rad, t.accent.fade(t.k), 2.0);
            }
            _ => {}
        }
        self.glow(id, a, rad, t.text.alpha(0.12));
        s.icon(g, r(a.x + 8.0, a.y, 24.0, a.h), 16.0, t.text2.mix(t.accent_text, k));
        let style = if on { STRONG } else { BODY };
        s.text(label, r(a.x + 42.0, a.y, a.w - 48.0, a.h), style, t.text2.mix(t.text, k));
        self.ring(id, a, rad);
        p.clicked
    }

    /// Heights measured while drawing, used to size the background on the next frame.
    pub fn height(&self, key: u64) -> f32 {
        self.m.heights.get(&key).copied().unwrap_or(0.0)
    }
    pub fn set_height(&mut self, key: u64, h: f32) {
        if (self.height(key) - h).abs() > 0.5 {
            self.m.heights.insert(key, h);
            self.m.busy = true;
        }
    }

    /// Smooth scrolling for a view `a` with `total` content height. Returns the offset to draw at.
    pub fn scroll(&mut self, a: R, total: f32) -> f32 {
        let max = (total - a.h).max(0.0);
        if !self.blocked && a.has(self.i.x, self.i.y) {
            self.m.scroll -= self.i.wheel * 90.0;
        }
        if self.i.take(VK_NEXT) {
            self.m.scroll += a.h * 0.85;
        }
        if self.i.take(VK_PRIOR) {
            self.m.scroll -= a.h * 0.85;
        }
        let id = hash("scrollbar");
        let bar = (a.h * a.h / total.max(1.0)).max(32.0);
        let lane = r(a.right() - 12.0, a.y, 12.0, a.h);
        let hover = max > 0.0 && !self.blocked && lane.has(self.i.x, self.i.y);
        if hover && self.i.pressed {
            self.m.active = id;
        }
        if self.m.active == id {
            self.m.scroll = (self.i.y - a.y - bar / 2.0) / (a.h - bar).max(1.0) * max;
            if self.i.released {
                self.m.active = 0;
            }
        }
        self.m.scroll = self.m.scroll.clamp(0.0, max);
        let to = self.m.scroll;
        let y = match self.t.sm {
            Some(_) => self.m.spring(id, to, 22.0, 1.0),
            None => self.m.ease(id, to, 120.0),
        };
        if max > 0.0 {
            let held = hover || self.m.active == id;
            let k = self.m.ease(id ^ HOVER, held as u8 as f32, EASE);
            let mut seen = 1.0;
            if self.t.sm.is_some() {
                // The mark only shows for a moment after scrolling.
                if held || (y - to).abs() > 0.5 {
                    self.m.scrolled = Some(Instant::now());
                }
                let left = self.m.scrolled.map_or(0, |t| 900u128.saturating_sub(t.elapsed().as_millis()) as u32);
                if left > 0 {
                    self.m.wake = Some(self.m.wake.map_or(left + 5, |w| w.min(left + 5)));
                }
                seen = self.m.ramp(id ^ OPEN, (left > 0) as u8 as f32, 0.15).max(1.0 - self.t.k);
            }
            let w = 3.0 + self.t.between(4.0, 3.0) * k;
            let top = a.y + 4.0 + (a.h - bar - 8.0) * (y / max).clamp(0.0, 1.0);
            self.s.fill(r(a.right() - 3.0 - w, top, w, bar), w / 2.0, self.t.text.alpha((0.28 + 0.2 * k) * seen));
        }
        y.round()
    }
    /// Scroll so a keyboard-focused control is visible.
    pub fn reveal(&mut self, a: R, view: R) {
        if a.y < view.y + 8.0 {
            self.m.scroll -= view.y + 8.0 - a.y;
            self.m.busy = true;
        } else if a.bottom() > view.bottom() - 8.0 {
            self.m.scroll += a.bottom() - view.bottom() + 8.0;
            self.m.busy = true;
        }
    }

    /// Draw the open dropdown on top of everything. Call last.
    pub fn finish(self) {
        let Ui { s, t, m, i, .. } = self;
        let t = *t;
        let released = i.released;
        if m.menu.is_none()
            && let Some((at, rad, k)) = m.cool()
        {
            s.fill(at, rad, t.hover.fade(k));
        }
        // A list that was just closed is still there for a moment, but no longer listens.
        let (open, out) = match (m.menu.take(), m.gone.take()) {
            (Some(menu), _) => (Some(menu), None),
            (None, Some((menu, age))) => (Some(menu), Some(age + m.dt / motion::LEAVE)),
            _ => (None, None),
        };
        if let Some(mut menu) = open.filter(|_| out.is_none_or(|k| k < 1.0 && t.sm.is_some())) {
            // Only the press that opened the menu is still held on its first frame.
            let (w, h) = s.size();
            let (row, count) = (34.0, menu.items.len() as f32);
            let shown = count.min(((h - 24.0) / row).floor().max(1.0)).min(14.0);
            let pad = if t.sm.is_some() { 7.0 } else { 4.0 };
            let mh = shown * row + 2.0 * pad;
            menu.top = (menu.top - if out.is_none() { i.wheel * 3.0 } else { 0.0 }).clamp(0.0, count - shown).round();
            let y = (menu.at.y - pad - (menu.sel as f32 - menu.top) * row).clamp(8.0, (h - mh - 8.0).max(8.0));
            let mw = menu.at.w.max(160.0);
            let a = r(menu.at.x.min(w - mw - 8.0), y, mw, mh);
            let k = match (t.sm, out) {
                (Some(_), Some(age)) => 1.0 - motion::leave(age),
                (Some(_), None) => motion::ease(m.ramp(menu.id ^ OPEN, 1.0, motion::POPOVER)),
                _ => m.ease(menu.id ^ OPEN, 1.0, 110.0),
            };
            let sheet = t.sm.is_some() && k < 1.0;
            if sheet {
                m.busy = true;
                s.veil(a.inset(-12.0), k);
                let size = if out.is_some() { 0.96 + 0.04 * k } else { 0.93 + 0.07 * k };
                s.posed(a, (size, size), 0.0);
            }
            for n in 1..=6 {
                let d = n as f32 * 1.6;
                let sh = r(a.x - d, a.y - d + 4.0, a.w + 2.0 * d, a.h + 2.0 * d);
                s.fill(sh, t.rad(8.0, 18.0) + d, Rgba(0.0, 0.0, 0.0, 0.035 * k));
            }
            s.fill(a, t.rad(8.0, 18.0), t.raised);
            s.stroke(a, t.rad(8.0, 18.0), t.edge, 1.0);
            let mut pick = None;
            if count > shown {
                let part = (mh - 12.0) / count;
                s.fill(r(a.right() - 5.0, a.y + 6.0 + menu.top * part, 3.0, shown * part), 1.5, t.text.alpha(0.3));
            }
            for (n, it) in menu.items.iter().enumerate().skip(menu.top as usize).take(shown as usize) {
                let b = r(a.x + pad, a.y + pad + (n as f32 - menu.top) * row, a.w - 2.0 * pad, row);
                let over = out.is_none() && i.inside && b.has(i.x, i.y);
                if over && !m.keyboard {
                    menu.hover = n;
                }
                match &t.sm {
                    Some(x) if n == menu.hover => {
                        let (at, rad, k) = m.hot(x, menu.id, r(b.x, a.y + pad + (n as f32 - menu.top) * row, b.w, b.h).inset(1.0), t.rad(5.0, 11.0), over && m.active != 0);
                        s.fill(at, rad, t.hover.fade(k));
                    }
                    None if n == menu.hover => s.fill(b.inset(1.0), 5.0, t.hover),
                    _ => {}
                }
                if n == menu.sel {
                    s.icon(glyph::CHECK, r(b.x + 6.0, b.y, 16.0, b.h), 12.0, t.accent_text);
                }
                s.text(it, r(b.x + 28.0, b.y, b.w - 34.0, b.h), BODY, t.text.fade(k));
                if over && released && m.active == 0 && k > 0.2 {
                    pick = Some(n);
                }
            }
            if sheet {
                s.unzoomed();
                s.unveil();
            }
            if let Some(age) = out {
                m.gone = Some((menu, age));
                return Self::tooltip(s, &t, m, released);
            }
            if i.take(VK_DOWN) {
                menu.hover = (menu.hover + 1).min(menu.items.len().saturating_sub(1));
                m.keyboard = true;
            }
            if i.take(VK_UP) {
                menu.hover = menu.hover.saturating_sub(1);
                m.keyboard = true;
            }
            // Typing a letter jumps to the next entry that starts with it.
            for c in std::mem::take(&mut i.chars).chars().filter(|c| c.is_alphanumeric()) {
                let starts = |x: &String| x.to_lowercase().starts_with(c.to_ascii_lowercase());
                let len = menu.items.len();
                if let Some(n) = (1..=len).map(|d| (menu.hover + d) % len).find(|n| starts(&menu.items[*n])) {
                    (menu.hover, m.keyboard) = (n, true);
                }
            }
            if m.keyboard {
                let at = menu.hover as f32;
                menu.top = menu.top.clamp((at - shown + 1.0).max(0.0), at);
            }
            if k > 0.2 && (i.take(VK_RETURN) || i.take(VK_SPACE)) {
                pick = Some(menu.hover);
            }
            let close = i.take(VK_ESCAPE) || (i.pressed && !a.has(i.x, i.y));
            if let Some(n) = pick {
                m.picked = Some((menu.id, n));
                m.busy = true;
                m.gone = t.sm.map(|_| (menu, 0.0));
            } else if close {
                m.busy = true;
                m.gone = t.sm.map(|_| (menu, 0.0));
            } else {
                m.menu = Some(menu);
            }
        }
        Self::tooltip(s, &t, m, released);
    }
    /// The tooltip, on top of everything.
    fn tooltip(s: &Surface, t: &Theme, m: &mut Mem, released: bool) {
        if m.tip.is_none() {
            m.anim.remove(&hash("tip"));
        }
        if let (Some((text, at)), false) = (m.tip.take(), m.menu.is_some()) {
            let (w, h) = s.size();
            let (tw, th) = s.measure(&text, CAPTION.wrap(), 300.0);
            let (tw, th) = (tw + 19.0, th + 10.0);
            let x = (at.mid().0 - tw / 2.0).clamp(6.0, (w - tw - 6.0).max(6.0));
            let below = at.bottom() + 8.0;
            let y = if below + th + 2.0 > h { at.y - th - 8.0 } else { below };
            let a = r(x, y, tw, th);
            let mut k = 1.0;
            if t.sm.is_some() {
                m.anim.entry(hash("tip")).or_insert(0.0);
                k = motion::ease(m.ramp(hash("tip"), 1.0, motion::POPOVER));
            }
            if k < 1.0 {
                s.veil(a.inset(-8.0), k);
            }
            for n in 1..=4 {
                let d = n as f32 * 1.3;
                s.fill(r(a.x - d, a.y - d + 2.0, a.w + 2.0 * d, a.h + 2.0 * d), t.rad(5.0, 11.0) + d, Rgba(0.0, 0.0, 0.0, 0.04));
            }
            s.fill(a, t.rad(5.0, 11.0), t.raised);
            s.stroke(a, t.rad(5.0, 11.0), t.edge, 1.0);
            s.text(&text, r(a.x + 9.0, a.y + 5.0, a.w - 18.0, a.h - 10.0), CAPTION.wrap(), t.text);
            if k < 1.0 {
                s.unveil();
            }
        }
        if released {
            m.active = 0;
        }
    }
}
