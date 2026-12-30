//! A small immediate-mode control kit: every frame describes the window, `Mem` keeps what must last.
use crate::{config::Hotkey, gfx::*, theme::Theme};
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
}

#[derive(Default)]
pub struct Mem {
    anim: HashMap<u64, f32>,
    /// How fast springs are moving.
    pace: HashMap<u64, f32>,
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
            for _ in 0..8 {
                let dt = self.dt / 8.0;
                *pace += (omega * omega * (to - v) - 2.0 * zeta * omega * *pace) * dt;
                v += *pace * dt;
            }
            self.busy = true;
        }
        self.anim.insert(id, v);
        v
    }
    pub fn start(&mut self, id: u64, from: f32) {
        self.anim.insert(id, from);
    }
    /// Forget per-page state when switching pages.
    pub fn forget(&mut self) {
        self.scroll = 0.0;
        self.focus = 0;
        self.menu = None;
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
        if let Some(x) = &t.sm {
            m.dt = if x.still { 1000.0 } else { m.dt * x.speed };
        }
        (m.busy, m.wake, m.tip) = (false, None, None);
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
        let sh = self.shade(id, p);
        let (t, s) = (*self.t, self.s);
        let rad = self.rad(a, 12.0);
        s.fill(a, rad, sh);
        s.fill(a, rad, t.accent.alpha(0.2 * k));
        self.glow(id, a, rad, t.text.alpha(0.12));
        icon(s, a, if enabled { t.text.mix(t.accent_text, k) } else { t.text.alpha(0.32) });
        self.ring(id, a, rad);
        self.tip(key, tip, a, p.hover);
        p.clicked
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
            let k = since.elapsed().as_secs_f32() / 0.42 * x.speed;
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
        let d = self.m.ease(id ^ DOWN, p.down as u8 as f32, 70.0);
        (h, d)
    }
    fn shade(&mut self, id: u64, p: Resp) -> Rgba {
        let (h, d) = self.hover(id, p);
        self.t.hover.fade(h * (1.0 - 0.4 * d))
    }

    pub fn button(&mut self, key: &str, label: &str, a: R, kind: Kind) -> bool {
        let id = hash(key);
        let p = self.act(id, a);
        let (h, d) = self.hover(id, p);
        let (t, s) = (*self.t, self.s);
        // Give a little under the press.
        let a = a.inset(if t.sm.is_some() { 1.6 * d } else { 0.9 * d });
        let rad = self.rad(a, 14.0);
        match kind {
            Kind::Primary => {
                s.fill(a, rad, self.accent(h, d));
                self.glow(id, a, rad, t.on_accent.alpha(0.18));
                s.text(label, a, STRONG.center(), t.on_accent);
            }
            _ => {
                let (fill, edge) = t.button();
                s.fill(a, rad, fill.mix(t.text, 0.07 * h * (1.0 - 0.6 * d)));
                s.stroke(a, rad, edge, 1.0);
                self.glow(id, a, rad, t.text.alpha(0.12));
                s.text(label, a, BODY.center(), if kind == Kind::Danger { t.danger } else { t.text });
            }
        }
        self.ring(id, a, rad);
        p.clicked
    }
    /// Lighten or darken away from the label so it never loses contrast.
    fn accent(&self, h: f32, d: f32) -> Rgba {
        let away = if self.t.on_accent.luma() > 0.5 { Rgba::hex(0) } else { Rgba::hex(0xFFFFFF) };
        self.t.accent.mix(away, 0.10 * h + 0.08 * d)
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
        let sh = self.shade(id, p);
        let rad = self.rad(a, 100.0);
        self.s.fill(a, rad, sh);
        self.glow(id, a, rad, self.t.text.alpha(0.12));
        self.s.icon(g, a, if p.down { 14.0 } else { 15.0 }, c);
        self.ring(id, a, rad);
        p
    }
    pub fn toggle(&mut self, key: &str, on: &mut bool, a: R) -> bool {
        let id = hash(key);
        let p = self.act(id, a);
        if p.clicked {
            *on = !*on;
        }
        if let Some(x) = self.t.sm {
            let to = *on as u8 as f32;
            let k = if x.springy { self.m.spring(id ^ ON, to, 25.0, 0.62) } else { self.m.ease(id ^ ON, to, 160.0) };
            let (h, d) = self.hover(id, p);
            let (t, s) = (*self.t, self.s);
            let b = r(a.right() - 42.0, a.y + (a.h - 24.0) / 2.0, 42.0, 24.0);
            let c = k.clamp(0.0, 1.0);
            s.fill(b, 12.0, x.track.mix(t.accent, c).mix(t.text, 0.05 * h));
            self.glow(id, b, 12.0, t.text.alpha(0.12));
            // Swings a little past its place, and gets longer under the press.
            let (cx, long) = ((b.x + 12.0 + k * 18.0).clamp(b.x + 10.0, b.right() - 10.0), d * 3.0);
            let knob = r(cx - 8.5 - long * c, b.y + 3.5, 17.0 + long, 17.0);
            s.fill(knob, 8.5, if t.dark { t.text } else { Rgba::hex(0xFFFFFF) }.mix(t.on_accent, c));
            self.ring(id, b, 12.0);
            return p.clicked;
        }
        let k = self.m.ease(id ^ ON, *on as u8 as f32, 160.0);
        let (h, d) = self.hover(id, p);
        let (t, s) = (*self.t, self.s);
        let b = r(a.right() - 40.0, a.y + (a.h - 20.0) / 2.0, 40.0, 20.0);
        s.fill(b, 10.0, t.raised.mix(t.accent, k));
        if k < 0.99 {
            s.stroke(b, 10.0, t.text2.fade(1.0 - k), 1.0);
        }
        let (rad, long) = (6.0 + h * 0.8, d * 3.0);
        let cx = b.x + 10.0 + k * 20.0;
        let knob = r(cx - rad - long * k, b.y + 10.0 - rad, 2.0 * rad + long, 2.0 * rad);
        s.fill(knob, rad, t.text2.mix(t.on_accent, k));
        self.ring(id, b, 10.0);
        p.clicked
    }
    /// Returns true while the value changes. `step` is also the arrow-key step.
    #[allow(clippy::too_many_arguments)]
    pub fn slider(&mut self, key: &str, v: &mut f32, lo: f32, hi: f32, step: f32, label: &str, a: R) -> bool {
        let id = hash(key);
        let p = self.act(id, a);
        let track = r(a.x + 72.0, a.y + a.h / 2.0 - 2.0, a.w - 82.0, 4.0);
        // The smooth look fills a thick bar instead of moving a knob along a line.
        let thick = self.t.sm.map(|x| (x, r(a.x + 72.0, a.y + a.h / 2.0 - 13.0, a.w - 72.0, 26.0)));
        let track = thick.map_or(track, |(_, b)| r(b.x + 13.0, b.y, b.w - 26.0, b.h));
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
        if let Some((x, b)) = thick {
            let rad = t.rad(0.0, 13.0);
            s.fill(b, rad, x.track.mix(t.text, 0.05 * h));
            s.fill(r(b.x, b.y, 26.0 + track.w * k, b.h), rad, t.accent);
            self.ring(id, b, rad);
            return *v != old;
        }
        s.fill(track, 2.0, t.text.alpha(0.22));
        s.fill(r(track.x, track.y, track.w * k, 4.0), 2.0, t.accent);
        let (cx, cy) = (track.x + track.w * k, track.y + 2.0);
        s.circle(cx, cy, 10.0, t.bg.mix(t.text, 0.22));
        s.circle(cx, cy, 9.0, t.raised);
        s.circle(cx, cy, 5.0 + h * 1.5, t.accent);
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
        s.text(items.get(*sel).map_or("", |x| x), r(a.x + 11.0, a.y, a.w - 40.0, a.h), BODY, t.text);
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
        s.fill(a, rad, x.well);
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
        s.fill(mark, (rad - 3.0).max(0.0), x.lifted);
        for (n, (i, c)) in items.iter().zip(&cells).enumerate() {
            let over = p.hover && c.has(self.i.x, self.i.y);
            s.text(i, *c, BODY.center(), if n == *sel || over { t.text } else { t.text2 });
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
            self.m.edit = Edit { id, caret: len, all: len > 0, draft: None };
        } else if self.m.focus != id && self.m.edit.id == id {
            self.m.edit.id = 0;
        }
        let on = self.m.edit.id == id;
        let changed = on && self.type_into(text, secret);
        let (t, s) = (*self.t, self.s);
        let rad = self.rad(a, 14.0);
        let (idle, edge) = t.sm.map_or((t.raised, t.edge), |x| (x.well, t.edge.alpha(0.0)));
        s.fill(a, rad, if on { t.sm.map_or(t.bg, |x| x.well) } else { idle });
        s.stroke(a, rad, if on { t.accent } else { edge }, if on { 2.0 } else { 1.0 });
        let inner = r(a.x + 11.0, a.y, a.w - 22.0, a.h);
        let caret = |x: f32| s.fill(r(x, a.y + 8.0, 1.5, a.h - 16.0), 0.0, t.text);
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
        let sh = self.shade(id, p);
        let (t, s) = (*self.t, self.s);
        let rad = self.rad(a, 12.0);
        s.fill(a, rad, sh);
        match t.sm {
            // One outline that glides from page to page.
            Some(x) if on => {
                let y = self.m.spring(hash("navmark"), a.y, 22.0, if x.springy { 0.82 } else { 1.0 });
                let mark = r(a.x, y, a.w, a.h);
                s.fill(mark, rad, t.panel);
                s.stroke(mark, rad, t.accent, 2.0);
            }
            Some(_) => {}
            None => s.fill(a, rad, t.accent.alpha(0.16 * k)),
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
        let y = self.m.ease(id, to, 120.0);
        if max > 0.0 {
            let k = self.m.ease(id ^ HOVER, (hover || self.m.active == id) as u8 as f32, EASE);
            let w = 3.0 + 4.0 * k;
            let top = a.y + 4.0 + (a.h - bar - 8.0) * (y / max).clamp(0.0, 1.0);
            self.s.fill(r(a.right() - 3.0 - w, top, w, bar), w / 2.0, self.t.text.alpha(0.28 + 0.2 * k));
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
        if let Some(mut menu) = m.menu.take() {
            // Only the press that opened the menu is still held on its first frame.
            let (w, h) = s.size();
            let (row, count) = (34.0, menu.items.len() as f32);
            let shown = count.min(((h - 24.0) / row).floor().max(1.0)).min(14.0);
            let pad = if t.sm.is_some() { 7.0 } else { 4.0 };
            let mh = shown * row + 2.0 * pad;
            menu.top = (menu.top - i.wheel * 3.0).clamp(0.0, count - shown).round();
            let y = (menu.at.y - pad - (menu.sel as f32 - menu.top) * row).clamp(8.0, (h - mh - 8.0).max(8.0));
            let mw = menu.at.w.max(160.0);
            let a = r(menu.at.x.min(w - mw - 8.0), y, mw, mh);
            let k = m.ease(menu.id ^ OPEN, 1.0, 110.0);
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
                let over = i.inside && b.has(i.x, i.y);
                if over && !m.keyboard {
                    menu.hover = n;
                }
                if n == menu.hover {
                    s.fill(b.inset(1.0), t.rad(5.0, 11.0), t.hover);
                }
                if n == menu.sel {
                    s.icon(glyph::CHECK, r(b.x + 6.0, b.y, 16.0, b.h), 12.0, t.accent_text);
                }
                s.text(it, r(b.x + 28.0, b.y, b.w - 34.0, b.h), BODY, t.text.fade(k));
                if over && released && m.active == 0 && k > 0.2 {
                    pick = Some(n);
                }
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
            } else if close {
                m.busy = true;
            } else {
                m.menu = Some(menu);
            }
        }
        if let (Some((text, at)), false) = (m.tip.take(), m.menu.is_some()) {
            let (w, h) = s.size();
            let (tw, th) = s.measure(&text, CAPTION.wrap(), 300.0);
            let (tw, th) = (tw + 19.0, th + 10.0);
            let x = (at.mid().0 - tw / 2.0).clamp(6.0, (w - tw - 6.0).max(6.0));
            let below = at.bottom() + 8.0;
            let y = if below + th + 2.0 > h { at.y - th - 8.0 } else { below };
            let a = r(x, y, tw, th);
            for n in 1..=4 {
                let d = n as f32 * 1.3;
                s.fill(r(a.x - d, a.y - d + 2.0, a.w + 2.0 * d, a.h + 2.0 * d), t.rad(5.0, 11.0) + d, Rgba(0.0, 0.0, 0.0, 0.04));
            }
            s.fill(a, t.rad(5.0, 11.0), t.raised);
            s.stroke(a, t.rad(5.0, 11.0), t.edge, 1.0);
            s.text(&text, r(a.x + 9.0, a.y + 5.0, a.w - 18.0, a.h - 10.0), CAPTION.wrap(), t.text);
        }
        if released {
            m.active = 0;
        }
    }
}
