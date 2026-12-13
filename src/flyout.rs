//! The themed menu used by the tray icon and the popup's service picker.
use crate::{
    app::{Ev, post},
    config,
    gfx::*,
    theme::Theme,
    ui::*,
    win,
    win::{Next, View},
};
use std::{cell::RefCell, rc::Rc};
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
}

/// Open next to a point in screen pixels, wherever it fits on that monitor.
pub fn open(items: Vec<Item>, at: POINT, width: f32) -> windows::core::Result<()> {
    let c = config::get();
    let theme = Theme::resolve(&c, None);
    let h = items.iter().map(|i| if i.ev.is_some() { ROW } else { GAP }).sum::<f32>() + 8.0;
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
        if self.closing || self.input.take(VK_ESCAPE) {
            return Next::Close;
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
            self.surface = Surface::new(h, pw, ph, win::dpi(h)).ok();
        }
        let Some(s) = &mut self.surface else { return Next::Close };
        if s.resize(pw, ph, pw as f32 / self.size.0).is_err() {
            return Next::Close;
        }
        let s = self.surface.as_ref().unwrap();
        let t = self.theme;
        s.begin();
        s.fill(r(0.0, 0.0, self.size.0, self.size.1), 0.0, t.backdrop(t.bg));
        let keyboard = self.mem.keyboard;
        let _ui = Ui::new(s, &t, &mut self.mem, &mut self.input);
        let mut y = 4.0;
        let mut chosen = None;
        for (n, it) in self.items.iter().enumerate() {
            if it.ev.is_none() {
                s.fill(r(12.0, y + GAP / 2.0 - 0.5, self.size.0 - 24.0, 1.0), 0.0, t.line);
                y += GAP;
                continue;
            }
            let a = r(4.0, y, self.size.0 - 8.0, ROW);
            let over = self.input.inside && a.has(self.input.x, self.input.y);
            if over && !keyboard {
                self.pick = Some(n);
            }
            if self.pick == Some(n) {
                s.fill(a.inset(1.0), 5.0, t.hover);
            }
            s.icon(it.icon, r(a.x + 8.0, a.y, 22.0, a.h), 15.0, t.text2);
            let note = if it.note.is_empty() { 0.0 } else { s.measure(&it.note, CAPTION, 400.0).0 + 10.0 };
            s.text(&it.label, r(a.x + 40.0, a.y, a.w - 50.0 - note, a.h), BODY, t.text);
            s.text(&it.note, r(a.right() - note - 8.0, a.y, note, a.h), CAPTION.right(), t.text2);
            if over && self.input.released {
                chosen = Some(n);
            }
            y += ROW;
        }
        if go {
            chosen = self.pick;
        }
        if s.end().is_err() {
            return Next::Close;
        }
        if let Some(n) = chosen {
            if let Some(e) = self.items[n].ev.take() {
                post(e);
            }
            return Next::Close;
        }
        Next::Idle
    }
}
