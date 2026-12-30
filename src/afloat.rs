//! Things the smooth look lets float over the screen for a moment: the snip on its way into the popup, the
//! snip that hangs on the pointer while it's dragged, and the light at the edge of the screen. Clicks go
//! through all of them, and none exists while nothing moves.
use crate::{
    gfx::{Pixels, Rgba, Surface, r},
    motion::{self, FOLLOW, Moving, SWING},
    smooth::Smooth,
    win,
};
use std::time::Instant;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Com::IDataObject, Ole::*, SystemServices::*},
    UI::WindowsAndMessaging::*,
};
use windows::core::*;

const THROUGH: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0);

/// A window of ours that goes away with its owner.
struct Pane(HWND);
impl Pane {
    fn new(more: WINDOW_EX_STYLE, at: RECT, hidden: bool) -> Result<Pane> {
        unsafe {
            let (w, h) = (at.right - at.left, at.bottom - at.top);
            let p = Pane(CreateWindowExW(THROUGH | more, w!("STATIC"), None, WS_POPUP, at.left, at.top, w, h, None, None, Some(win::instance()), None)?);
            if hidden {
                let _ = SetWindowDisplayAffinity(p.0, WDA_EXCLUDEFROMCAPTURE);
            }
            Ok(p)
        }
    }
}
impl Drop for Pane {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// A picture in a window of its own. Only moved, scaled and turned once it is drawn.
struct Picture {
    // Goes before the window it draws into.
    surface: Surface,
    pane: Pane,
    side: i32,
}
impl Picture {
    /// `w` and `h` are its size in pixels at scale 1.
    fn new(p: &Pixels, (w, h): (f32, f32), rad: f32, hidden: bool) -> Result<Picture> {
        // Room to turn and to be a little larger.
        let side = (w.hypot(h) * 1.2).ceil() as i32 + 4;
        let pane = Pane::new(WS_EX_NOREDIRECTIONBITMAP, RECT { left: -32000, top: -32000, right: side - 32000, bottom: side - 32000 }, hidden)?;
        unsafe { SetLayeredWindowAttributes(pane.0, COLORREF(0), 255, LWA_ALPHA) }?;
        let s = Surface::floating(pane.0, side as u32, side as u32)?;
        let b = s.bitmap(p)?;
        let mid = side as f32 / 2.0;
        let a = r((mid - w / 2.0).round(), (mid - h / 2.0).round(), w.round(), h.round());
        s.begin();
        for n in 1..=6 {
            let d = n as f32 * 2.0;
            s.fill(r(a.x - d, a.y - d + 4.0, a.w + 2.0 * d, a.h + 2.0 * d), rad + d, Rgba(0.0, 0.0, 0.0, 0.035));
        }
        s.photo(&b, a, a, rad);
        s.stroke(a, rad, Rgba(1.0, 1.0, 1.0, 0.28), 1.0);
        s.turn(1.0, 0.0, 0.0);
        s.end()?;
        Ok(Picture { surface: s, pane, side })
    }
    /// Put its middle somewhere on the screen.
    fn pose(&self, (x, y): (f32, f32), scale: f32, opacity: f32, degrees: f32) {
        self.surface.turn(scale, opacity, degrees);
        let half = self.side as f32 / 2.0;
        let f = SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER;
        unsafe {
            let _ = SetWindowPos(self.pane.0, Some(HWND_TOPMOST), (x - half).round() as i32, (y - half).round() as i32, 0, 0, f);
        }
    }
}

/// The snip flies from the pointer into the popup.
pub struct Flight {
    pic: Picture,
    from: (f32, f32),
    small: f32,
    t: f32,
}
impl Flight {
    /// `to`: middle and width of the place it lands, in pixels. `room` is the screen it starts on.
    pub fn new(p: &Pixels, natural: u32, from: POINT, room: RECT, to: (f32, f32, f32), k: f32, hidden: bool) -> Result<Flight> {
        let across = (room.right - room.left) as f32;
        let w = (natural as f32).min(across / 3.0).max(to.2);
        let h = (w * p.h as f32 / p.w.max(1) as f32).min((room.bottom - room.top) as f32 * 0.6);
        let w = h * p.w as f32 / p.h.max(1) as f32;
        let small = to.2 / w.max(1.0);
        // All of it on the screen.
        let on = |at: i32, size: f32, lo: i32, hi: i32| {
            let (lo, hi) = (lo as f32 + size / 2.0 + 12.0 * k, hi as f32 - size / 2.0 - 12.0 * k);
            (at as f32).min(hi).max(lo)
        };
        let from = (on(from.x, w, room.left, room.right), on(from.y, h, room.top, room.bottom));
        Ok(Flight { pic: Picture::new(p, (w, h), 6.0 * k / small, hidden)?, from, small, t: 0.0 })
    }
    /// True once it's there.
    pub fn step(&mut self, dt: f32, to: (f32, f32)) -> bool {
        self.t += dt / motion::FLIGHT;
        let (side, down, size, seen) = motion::fly(self.t.min(1.0), self.small);
        let at = (self.from.0 + (to.0 - self.from.0) * side, self.from.1 + (to.1 - self.from.1) * down);
        self.pic.pose(at, size, seen, 0.0);
        self.t >= 1.0
    }
}

/// The snip hangs on the pointer: it gets picked up, leans into the way it goes, and shrinks into the
/// place it's dropped on.
pub struct Held {
    pic: Picture,
    size: Moving,
    lean: Moving,
    last: (i32, Instant),
    speed: f32,
    dropped: Option<f32>,
    drop_at: (f32, f32),
    /// How far its middle is above the pointer.
    grip: f32,
}
impl Held {
    pub fn new(p: &Pixels, k: f32, hidden: bool) -> Result<Held> {
        let fit = (220.0 * k / p.w as f32).min(160.0 * k / p.h as f32);
        let (w, h) = (p.w as f32 * fit, p.h as f32 * fit);
        let at = win::cursor();
        Ok(Held {
            pic: Picture::new(p, (w, h), 10.0 * k, hidden)?,
            size: Moving::at(1.18),
            lean: Moving::default(),
            last: (at.x, Instant::now()),
            speed: 0.0,
            dropped: None,
            drop_at: (0.0, 0.0),
            // By its lower part, so that the place it goes to can be seen.
            grip: h * 0.36,
        })
    }
    pub fn let_go(&mut self) {
        self.dropped = Some(0.0);
        let p = win::cursor();
        self.drop_at = (p.x as f32, p.y as f32);
    }
    /// True once it's gone.
    pub fn step(&mut self, x: &Smooth) -> bool {
        let p = win::cursor();
        let dt = self.last.1.elapsed().as_secs_f32().clamp(0.001, 0.05);
        let now = (p.x - self.last.0) as f32 / dt;
        self.last = (p.x, Instant::now());
        // The pointer is only heard now and then; the average is what counts.
        self.speed += (now - self.speed) * (1.0 - (-dt / 0.05).exp());
        let dt = dt * x.speed;
        self.lean.go((self.speed * -0.006).clamp(-10.0, 10.0), x.on(SWING), dt, 0.01);
        let (mut opacity, mut at) = (0.92, (p.x as f32, p.y as f32));
        let mut to = 1.0;
        if let Some(t) = &mut self.dropped {
            *t += dt / motion::POPOVER;
            if *t >= 1.0 {
                return true;
            }
            (to, opacity, at) = (0.35, 0.92 * (1.0 - motion::ease(*t)), self.drop_at);
        }
        self.size.go(to, x.on(FOLLOW), dt, 0.001);
        // It turns around the pointer, not around its own middle.
        let (sin, cos) = self.lean.x.to_radians().sin_cos();
        let up = self.grip * self.size.x;
        self.pic.pose((at.0 + up * sin, at.1 - up * cos), self.size.x, opacity, self.lean.x);
        false
    }
}

/// Light that comes up at the edge of the screen where the popup arrives.
pub struct Glow {
    pane: Pane,
    color: Rgba,
    /// Middle of the light on the edge, and which way the screen is.
    at: (i32, i32),
    up: bool,
    size: (i32, i32),
    t: f32,
}
impl Glow {
    /// `over` is the width of the popup in pixels; the light has to be seen on both sides of it.
    pub fn new(color: Rgba, at: (i32, i32), up: bool, over: i32, k: f32, hidden: bool) -> Result<Glow> {
        let size = (over + (460.0 * k) as i32, (75.0 * k) as i32);
        Ok(Glow { pane: Pane::new(WINDOW_EX_STYLE(0), RECT::default(), hidden)?, color, at, up, size, t: 0.0 })
    }
    /// True once it's out.
    pub fn step(&mut self, dt: f32) -> bool {
        let first = self.t == 0.0;
        self.t += dt / motion::BLOOM;
        if self.t >= 1.0 {
            return true;
        }
        let zoom = 0.35 + 0.65 * motion::ease(self.t);
        let shine = if self.t < 0.16 { self.t / 0.16 } else { 1.0 - (self.t - 0.16) / 0.84 };
        self.paint(zoom, shine, first).is_err()
    }
    fn paint(&self, zoom: f32, shine: f32, first: bool) -> Result<()> {
        let ((w, h), c) = (self.size, self.color);
        let to = POINT { x: self.at.0 - w / 2, y: if self.up { self.at.1 - h } else { self.at.1 } };
        let size = SIZE { cx: w, cy: h };
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let done = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0).and_then(|bmp| {
                let px = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
                let (rx, ry) = (w as f32 / 2.0 * zoom, h as f32 * zoom);
                for (y, row) in px.chunks_exact_mut(w as usize).enumerate() {
                    let y = if self.up { h as f32 - y as f32 - 0.5 } else { y as f32 + 0.5 } / ry;
                    for (x, p) in row.iter_mut().enumerate() {
                        let x = (x as f32 + 0.5 - w as f32 / 2.0) / rx;
                        let far = x * x + y * y;
                        if far < 1.0 {
                            let near = 1.0 - far.sqrt();
                            let a = near * near * (3.0 - 2.0 * near) * 0.55;
                            let b = |v: f32, n: u32| ((v * a * 255.0 + 0.5) as u32) << n;
                            *p = b(1.0, 24) | b(c.0, 16) | b(c.1, 8) | b(c.2, 0);
                        }
                    }
                }
                let old = SelectObject(dc, bmp.into());
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: (shine * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
                let done = UpdateLayeredWindow(self.pane.0, Some(screen), Some(&to), Some(&size), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
                SelectObject(dc, old);
                let _ = DeleteObject(bmp.into());
                done
            });
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            if first {
                let _ = ShowWindow(self.pane.0, SW_SHOWNOACTIVATE);
            }
            done
        }
    }
}

/// Says when a drag ends. Windows draws the usual pointers; the picture is ours.
#[implement(IDropSource)]
struct Source;
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        match () {
            _ if escape.as_bool() || keys.contains(MK_RBUTTON) => DRAGDROP_S_CANCEL,
            _ if !keys.contains(MK_LBUTTON) => DRAGDROP_S_DROP,
            _ => S_OK,
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}
/// Drag something without the picture Windows would show. Returns when the button is up.
pub fn drag(data: &IDataObject) -> Result<()> {
    let source: IDropSource = Source.into();
    let mut effect = DROPEFFECT_NONE;
    unsafe { DoDragDrop(data, &source, DROPEFFECT_COPY, &mut effect) }.ok()
}
