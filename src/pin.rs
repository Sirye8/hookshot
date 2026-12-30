//! A snip pinned above other windows. Drag to move, scroll to resize, Ctrl+scroll to fade.
use crate::{
    app::Snip,
    config,
    gfx::*,
    theme::Theme,
    ui::{Input, glyph},
    win,
    win::{Next, View},
};
use std::{cell::RefCell, rc::Rc};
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
    alpha: f32,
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
    let v = Rc::new(RefCell::new(Pin { px, surface: None, bitmap: None, input: Input::default(), zoom, alpha: 1.0 }));
    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
    let rect = RECT { left: x, top: y, right: x + w.max(48), bottom: y + h.max(48) };
    let win = win::create(v, w!("Pinned snip"), ex, WS_POPUP, rect)?;
    let c = config::get();
    let solid = config::Config { material: config::Material::Solid, ..(*c).clone() };
    // A picture needs no glass, only the frame Windows gives it.
    let mut theme = Theme::resolve(&solid, None);
    let corners = match theme.sm.take() {
        Some(x) if x.round < 0.25 => config::Corners::Square,
        Some(_) => config::Corners::Round,
        None => c.corners,
    };
    win::dress(win, &theme, corners, true);
    unsafe {
        let _ = SetLayeredWindowAttributes(win, COLORREF(0), 255, LWA_ALPHA);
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
                    self.alpha = (self.alpha + d * 0.08).clamp(0.2, 1.0);
                    unsafe {
                        let _ = SetLayeredWindowAttributes(h, COLORREF(0), (self.alpha * 255.0) as u8, LWA_ALPHA);
                    }
                } else {
                    let old = self.zoom;
                    let small = 48.0 / self.px.w.min(self.px.h) as f32;
                    self.zoom = (old * 1.1f32.powf(d)).clamp(small.min(1.0), 8.0f32.min(8000.0 / self.px.w.max(self.px.h) as f32));
                    let mut a = RECT::default();
                    unsafe {
                        let _ = GetWindowRect(h, &mut a);
                        let (nw, nh) = ((self.px.w as f32 * self.zoom) as i32, (self.px.h as f32 * self.zoom) as i32);
                        // Grow around the middle.
                        let (x, y) = ((a.left + a.right - nw) / 2, (a.top + a.bottom - nh) / 2);
                        let _ = SetWindowPos(h, None, x, y, nw, nh, SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                    win::redraw(h);
                }
                Some(LRESULT(0))
            }
            WM_DPICHANGED => Some(LRESULT(0)),
            _ => None,
        }
    }
    fn frame(&mut self, h: HWND) -> Next {
        if self.input.take(VK_ESCAPE) {
            return Next::Close;
        }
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
        if self.input.inside {
            s.fill(close, 5.0, Rgba(0.0, 0.0, 0.0, 0.66));
            s.icon(glyph::CLOSE, close, 12.0, Rgba::hex(0xFFFFFF));
        }
        let hit = self.input.released && close.has(self.input.x, self.input.y);
        if s.end().is_err() || hit { Next::Close } else { Next::Idle }
    }
}
