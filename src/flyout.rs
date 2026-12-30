//! The themed menu used by the tray icon and the popup's service picker.
use crate::{
    app::{Ev, post},
    config,
    gfx::*,
    motion,
    smooth::{self, Shadow},
    theme::Theme,
    ui::*,
    win,
    win::{Next, View},
};
use std::{cell::RefCell, rc::Rc, time::Instant};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows::core::w;

pub struct Item {
    pub icon: char,
    pub label: String,
    pub note: String,
    pub ev: Option<Ev>,
}
pub fn item(icon: char, label: &str, note: &str, ev: Ev) -> Item {
    Item { icon, label: label.into(), note: note.into(), ev: Some(ev) }
}
pub fn line() -> Item {
    Item { icon: ' ', label: String::new(), note: String::new(), ev: None }
}

const ROW: f32 = 36.0;
const GAP: f32 = 9.0;

pub struct Flyout {
    items: Vec<Item>,
    theme: Theme,
    surface: Option<Surface>,
    mem: Mem,
    input: Input,
    pick: Option<usize>,
    size: (f32, f32),
    closing: bool,
    shadow: Shadow,
    born: Instant,
    /// How visible it was when it started to close, and since when.
    gone: Option<(f32, Instant)>,
    shown: f32,
}

fn pad(t: &Theme) -> f32 {
    if t.sm.is_some() { 7.0 } else { 4.0 }
}
/// Open next to a point in screen pixels, wherever it fits on that monitor.
pub fn open(items: Vec<Item>, at: POINT, width: f32) -> windows::core::Result<()> {
    let c = config::get();
    let theme = Theme::resolve(&c, None);
    let h = items.iter().map(|i| if i.ev.is_some() { ROW } else { GAP }).sum::<f32>() + 2.0 * pad(&theme);
    let (info, k) = win::monitor_info(unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) });
    let (pw, ph) = ((width * k).round() as i32, (h * k).round() as i32);
    let a = info.rcWork;
    let gap = (8.0 * k) as i32;
    let x = (at.x - pw / 2).clamp(a.left + gap, (a.right - pw - gap).max(a.left + gap));
    let above = at.y - ph - gap;
    let y = if above >= a.top + gap { above } else { at.y + gap };
    let y = y.clamp(a.top + gap, (a.bottom - ph - gap).max(a.top + gap));
    let v = Rc::new(RefCell::new(Flyout {
        items,
        theme,
        surface: None,
        mem: Mem::default(),
        input: Input::default(),
        pick: None,
        size: (width, h),
        closing: false,
        shadow: Shadow::default(),
        born: Instant::now(),
        gone: None,
        shown: 0.0,
    }));
    let rect = RECT { left: x, top: y, right: x + pw, bottom: y + ph };
    let w = win::create(v, w!("Hookshot menu"), WS_EX_TOPMOST | WS_EX_TOOLWINDOW, WS_POPUP, rect)?;
    win::dress(w, &theme, c.corners, true);
    unsafe {
        let _ = ShowWindow(w, SW_SHOW);
        let _ = SetForegroundWindow(w);
    }
    win::redraw(w);
    Ok(())
}

impl Flyout {
    fn step(&self, by: i32) -> Option<usize> {
        let n = self.items.len() as i32;
        let start = self.pick.map_or(if by > 0 { -1 } else { n }, |p| p as i32);
        (1..=n).map(|i| (start + by * i).rem_euclid(n) as usize).find(|&i| self.items[i].ev.is_some())
    }
}

impl View for Flyout {
    fn input(&mut self) -> &mut Input {
        &mut self.input
    }
    fn message(&mut self, h: HWND, m: u32, w: WPARAM, _l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_ACTIVATE if w.0 as u32 & 0xFFFF == WA_INACTIVE => {
                self.closing = true;
                win::redraw(h);
                None
            }
            WM_MOUSEMOVE => {
                self.mem.keyboard = false;
                None
            }
            _ => None,
        }
    }
    fn frame(&mut self, h: HWND) -> Next {
        self.closing |= self.input.take(VK_ESCAPE);
        if self.closing && self.gone.is_none() {
            match self.theme.sm {
                Some(x) if !x.still && self.surface.is_some() => self.gone = Some((self.shown, Instant::now())),
                _ => return Next::Close,
            }
        }
        if self.closing {
            // Only fading out from here on.
            self.input = Input { inside: self.input.inside, x: self.input.x, y: self.input.y, ..Default::default() };
        }
        if self.input.take(VK_DOWN) || self.input.take(VK_TAB) {
            (self.pick, self.mem.keyboard) = (self.step(1), true);
        }
        if self.input.take(VK_UP) {
            (self.pick, self.mem.keyboard) = (self.step(-1), true);
        }
        let go = self.input.take(VK_RETURN) || self.input.take(VK_SPACE);
        let (pw, ph) = win::client_px(h);
        if self.surface.is_none() {
            self.surface = Surface::glass(h, pw, ph, win::dpi(h), &self.theme).ok();
        }
        let Some(s) = &mut self.surface else { return Next::Close };
        if s.resize(pw, ph, pw as f32 / self.size.0).is_err() {
            return Next::Close;
        }
        let s = self.surface.as_ref().unwrap();
        let t = self.theme;
        s.begin();
        let (whole, rad) = (r(0.0, 0.0, self.size.0, self.size.1), t.rad(0.0, 18.0));
        smooth::glass(s, &t, h, whole, rad);
        let mut moving = false;
        if let Some(x) = &t.sm {
            let gone = |since: Instant, secs: f32| since.elapsed().as_secs_f32() / secs * x.speed;
            let mut k = if x.still { 1.0 } else { motion::ease(gone(self.born, motion::POPOVER)) };
            let mut size = 0.93 + 0.07 * k;
            moving = k < 1.0;
            if let Some((from, since)) = self.gone {
                let out = gone(since, motion::LEAVE);
                if out >= 1.0 {
                    return Next::Close;
                }
                k = from * (1.0 - motion::leave(out));
                (size, moving) = (0.96 + 0.04 * k, true);
            }
            self.shown = k;
            s.form(rad, size, k);
            let mut b = RECT::default();
            unsafe {
                let _ = GetWindowRect(h, &mut b);
            }
            self.shadow.follow(h, &t, (b.left, b.top, b.right - b.left, b.bottom - b.top), s.scale, rad, k, false);
        }
        // In the usual look only what is in it comes in.
        let k = if t.sm.is_some() || t.still { 1.0 } else { motion::ease(self.born.elapsed().as_secs_f32() / 0.12) };
        moving |= k < 1.0;
        let keyboard = self.mem.keyboard;
        let ui = Ui::new(s, &t, &mut self.mem, &mut self.input);
        let p = pad(&t);
        let mut y = p - 6.0 * (1.0 - k);
        if k < 1.0 {
            s.veil(whole, k);
        }
        let mut chosen = None;
        for (n, it) in self.items.iter().enumerate() {
            if it.ev.is_none() {
                s.fill(r(12.0, y + GAP / 2.0 - 0.5, self.size.0 - 24.0, 1.0), 0.0, t.line);
                y += GAP;
                continue;
            }
            let a = r(p, y, self.size.0 - 2.0 * p, ROW);
            let over = !self.closing && ui.i.inside && a.has(ui.i.x, ui.i.y);
            if over && !keyboard {
                self.pick = Some(n);
            }
            let on = ui.m.ease(n as u64 + 2, (self.pick == Some(n)) as u8 as f32, 70.0);
            if self.pick == Some(n) || t.sm.is_none() && on > 0.0 {
                match &t.sm {
                    Some(x) => {
                        let (at, rad, k) = ui.m.hot(x, 1, a.inset(1.0), t.rad(5.0, 11.0), ui.taken());
                        s.fill(at, rad, t.hover.fade(k));
                    }
                    None => s.fill(a.inset(1.0), 5.0, t.hover.fade(on)),
                }
            }
            s.icon(it.icon, r(a.x + 8.0, a.y, 22.0, a.h), 15.0, t.text2);
            let note = if it.note.is_empty() { 0.0 } else { s.measure(&it.note, CAPTION, 400.0).0 + 10.0 };
            s.text(&it.label, r(a.x + 40.0, a.y, a.w - 50.0 - note, a.h), BODY, t.text);
            s.text(&it.note, r(a.right() - note - 8.0, a.y, note, a.h), CAPTION.right(), t.text2);
            if over && ui.i.released {
                chosen = Some(n);
            }
            y += ROW;
        }
        if k < 1.0 {
            s.unveil();
        }
        if go {
            chosen = self.pick;
        }
        smooth::rim(s, &t, whole, rad);
        if s.end().is_err() {
            return Next::Close;
        }
        if let Some(n) = chosen {
            if let Some(e) = self.items[n].ev.take() {
                post(e);
            }
            self.closing = true;
            return Next::Now;
        }
        if moving || self.mem.busy { Next::Now } else { Next::Idle }
    }
}
