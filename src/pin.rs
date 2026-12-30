//! A snip pinned above other windows. Drag to move, scroll to resize, Ctrl+scroll to fade.
use crate::{
    app::Snip,
    config,
    gfx::*,
    motion,
    theme::Theme,
    ui::{Input, glyph},
    win,
    win::{Next, View},
};
use std::{cell::RefCell, rc::Rc, time::Instant};
use windows::Win32::{
    Foundation::*,
    Graphics::{Direct2D::ID2D1Bitmap1, Gdi::*},
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows::core::w;

pub struct Pin {
    px: Pixels,
    surface: Option<Surface>,
    bitmap: Option<ID2D1Bitmap1>,
    input: Input,
    zoom: f32,
    /// How large it is right now, on its way to `zoom`.
    size: f32,
    clear_to: f32,
    near: f32,
    still: bool,
    alpha: f32,
    /// How fast it fades in and out with the smooth look, and how visible it is.
    fade: Option<f32>,
    shown: f32,
    last: Instant,
    closing: bool,
}
impl Pin {
    fn clear(&self, h: HWND) {
        unsafe {
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), (self.alpha * self.shown * 255.0) as u8, LWA_ALPHA);
        }
    }
}

pub fn open(snip: &Snip) -> windows::core::Result<()> {
    let (px, _) = decode(&snip.data, 4096)?;
    let at = win::cursor();
    let (info, _) = win::monitor_info(unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) });
    let a = info.rcWork;
    let fit = ((a.right - a.left) as f32 * 0.8 / px.w as f32).min((a.bottom - a.top) as f32 * 0.8 / px.h as f32);
    let zoom = fit.min(1.0);
    let (w, h) = ((px.w as f32 * zoom) as i32, (px.h as f32 * zoom) as i32);
    let (x, y) = ((a.left + a.right - w) / 2, (a.top + a.bottom - h) / 2);
    let c = config::get();
    let solid = config::Config { material: config::Material::Solid, ..(*c).clone() };
    // A picture needs no glass, only the frame Windows gives it.
    let mut theme = Theme::resolve(&solid, None);
    let still = theme.still;
    let fade = (!still).then(|| theme.sm.map_or(1.0, |x| x.speed));
    let shown = if fade.is_some() { 0.0 } else { 1.0 };
    let v = Rc::new(RefCell::new(Pin { px, surface: None, bitmap: None, input: Input::default(), zoom, size: zoom, clear_to: 1.0, near: 0.0, still, alpha: 1.0, fade, shown, last: Instant::now(), closing: false }));
    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
    let rect = RECT { left: x, top: y, right: x + w.max(48), bottom: y + h.max(48) };
    let win = win::create(v, w!("Pinned snip"), ex, WS_POPUP, rect)?;
    let corners = match theme.sm.take() {
        Some(x) if x.round < 0.25 => config::Corners::Square,
        Some(_) => config::Corners::Round,
        None => c.corners,
    };
    win::dress(win, &theme, corners, true);
    unsafe {
        let _ = SetLayeredWindowAttributes(win, COLORREF(0), (shown * 255.0) as u8, LWA_ALPHA);
        let _ = ShowWindow(win, SW_SHOW);
    }
    win::redraw(win);
    Ok(())
}

impl View for Pin {
    fn input(&mut self) -> &mut Input {
        &mut self.input
    }
    fn message(&mut self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            // Let Windows move it, except over the close button.
            WM_NCHITTEST => {
                let mut p = POINT { x: (l.0 as i16) as i32, y: ((l.0 >> 16) as i16) as i32 };
                unsafe {
                    let _ = ScreenToClient(h, &mut p);
                }
                let k = win::dpi(h);
                let (cw, _) = win::client_px(h);
                let close = p.x as f32 > cw as f32 - 36.0 * k && (p.y as f32) < 36.0 * k;
                self.input.inside = true;
                win::redraw(h);
                Some(LRESULT(if close { HTCLIENT } else { HTCAPTION } as isize))
            }
            WM_NCMOUSELEAVE | WM_MOUSELEAVE => {
                self.input.inside = false;
                win::redraw(h);
                None
            }
            WM_NCMOUSEMOVE => {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut t);
                }
                None
            }
            WM_NCLBUTTONDBLCLK => {
                unsafe {
                    let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let d = ((w.0 >> 16) as i16) as f32 / 120.0;
                let ctrl = w.0 & 0x0008 != 0;
                if ctrl {
                    self.clear_to = (self.clear_to + d * 0.08).clamp(0.2, 1.0);
                } else {
                    let small = 48.0 / self.px.w.min(self.px.h) as f32;
                    self.zoom = (self.zoom * 1.1f32.powf(d)).clamp(small.min(1.0), 8.0f32.min(8000.0 / self.px.w.max(self.px.h) as f32));
                }
                win::redraw(h);
                Some(LRESULT(0))
            }
            WM_DPICHANGED => Some(LRESULT(0)),
            _ => None,
        }
    }
    fn frame(&mut self, h: HWND) -> Next {
        self.closing |= self.input.take(VK_ESCAPE);
        let to = if self.closing { 0.0 } else { 1.0 };
        let dt = std::mem::replace(&mut self.last, Instant::now()).elapsed().as_secs_f32().min(0.034);
        if self.shown != to {
            let Some(speed) = self.fade else { return Next::Close };
            let step = if self.surface.is_none() { 0.0 } else { dt * speed / if self.closing { motion::LEAVE } else { motion::POPOVER } };
            self.shown = if self.closing { (self.shown - step).max(0.0) } else { (self.shown + step).min(1.0) };
            self.clear(h);
            if self.closing && self.shown == 0.0 {
                return Next::Close;
            }
        }
        let e = if self.still { 1.0 } else { 1.0 - (-dt * 20.0).exp() };
        let grows = self.size != self.zoom;
        if grows {
            self.size += (self.zoom - self.size) * e;
            if (self.size / self.zoom - 1.0).abs() < 0.002 {
                self.size = self.zoom;
            }
            let mut a = RECT::default();
            unsafe {
                let _ = GetWindowRect(h, &mut a);
                let (nw, nh) = ((self.px.w as f32 * self.size) as i32, (self.px.h as f32 * self.size) as i32);
                // Grow around the middle.
                let (x, y) = ((a.left + a.right - nw).div_euclid(2), (a.top + a.bottom - nh).div_euclid(2));
                let _ = SetWindowPos(h, None, x, y, nw, nh, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        if self.alpha != self.clear_to {
            self.alpha += (self.clear_to - self.alpha) * e;
            if (self.alpha - self.clear_to).abs() < 0.005 {
                self.alpha = self.clear_to;
            }
            self.clear(h);
        }
        let near = self.input.inside as u8 as f32;
        self.near = if self.still { near } else { self.near + (near - self.near).clamp(-dt / 0.12, dt / 0.12) };
        let moving = self.shown != to || self.size != self.zoom || self.alpha != self.clear_to || self.near != near;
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
        if self.bitmap.is_none() {
            self.bitmap = s.bitmap(&self.px).ok();
        }
        let (w, ht) = s.size();
        s.begin();
        s.fill(r(0.0, 0.0, w, ht), 0.0, Rgba::hex(0x202020));
        if let Some(b) = &self.bitmap {
            s.image(b, r(0.0, 0.0, w, ht), 1.0);
        }
        let close = r(w - 34.0, 6.0, 28.0, 28.0);
        if self.near > 0.0 {
            s.fill(close, 5.0, Rgba(0.0, 0.0, 0.0, 0.66 * self.near));
            s.icon(glyph::CLOSE, close, 12.0, Rgba::hex(0xFFFFFF).fade(self.near));
        }
        let hit = self.input.released && close.has(self.input.x, self.input.y);
        if s.end().is_err() {
            return Next::Close;
        }
        self.closing |= hit;
        if moving || self.closing { Next::Now } else { Next::Idle }
    }
}
