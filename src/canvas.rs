//! Zooming and panning a picture, shared by the editor and the text preview.
use crate::gfx::{R, r};
use std::time::Instant;
use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Default)]
pub struct Canvas {
    /// Screen units per picture pixel; `None` fits the window.
    zoom: Option<f32>,
    /// Picture point in the middle of the view.
    mid: (f32, f32),
    pub at: Place,
    /// Where it's going, and what that was worked out for.
    goal: Place,
    made: (R, f32, f32),
    last: Option<Instant>,
    /// The picture is held, so it follows at once.
    hand: bool,
    carried: bool,
    pub still: bool,
    pub moving: bool,
    drag: Option<(f32, f32)>,
    /// The plain wheel zooms instead of moving the picture.
    pub wheel_zooms: bool,
}
/// Where the picture is right now.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Place {
    pub k: f32,
    pub x: f32,
    pub y: f32,
}
impl Place {
    pub fn to_view(self, p: (f32, f32)) -> (f32, f32) {
        (self.x + p.0 * self.k, self.y + p.1 * self.k)
    }
    pub fn to_pic(self, p: (f32, f32)) -> (f32, f32) {
        ((p.0 - self.x) / self.k, (p.1 - self.y) / self.k)
    }
    pub fn rect(self, a: R) -> R {
        r(self.x + a.x * self.k, self.y + a.y * self.k, a.w * self.k, a.h * self.k)
    }
}

pub fn held(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0 as i32) < 0 }
}

impl Canvas {
    pub fn new(wheel_zooms: bool) -> Canvas {
        Canvas { wheel_zooms, ..Default::default() }
    }
    /// Work out the placement for this frame. `one` is the zoom at which pixels map one to one.
    pub fn layout(&mut self, area: R, w: f32, h: f32, one: f32) {
        let fit = (area.w / w).min(area.h / h).min(one);
        let k = match self.zoom {
            Some(z) => z.clamp(fit.min(one * 0.1), one * 16.0),
            None => fit,
        };
        if self.zoom.is_none() {
            self.mid = (w / 2.0, h / 2.0);
        }
        // Keep the picture centred on an axis where it fits, and never scroll past its edge.
        let axis = |mid: f32, size: f32, room: f32| {
            let half = room / k / 2.0;
            if size <= half * 2.0 { size / 2.0 } else { mid.clamp(half, size - half) }
        };
        self.mid = (axis(self.mid.0, w, area.w), axis(self.mid.1, h, area.h));
        let (cx, cy) = area.mid();
        // Whole pixels keep an unscaled picture sharp.
        let snap = |v: f32| (v / one).round() * one;
        self.goal = Place { k, x: snap(cx - self.mid.0 * k), y: snap(cy - self.mid.1 * k) };
        let dt = self.last.replace(Instant::now()).map_or(0.0, |t| t.elapsed().as_secs_f32()).min(0.034);
        let (old, now) = (self.made, (area, w, h));
        self.made = now;
        let held = std::mem::take(&mut self.hand);
        if self.still || held || old.0 != area {
            (self.at, self.moving, self.carried) = (self.goal, false, false);
            return;
        }
        if old != now && !std::mem::take(&mut self.carried) {
            // Another picture starts around the middle of the one before.
            let k = self.at.k;
            self.at.x += (old.1 - w) * k / 2.0;
            self.at.y += (old.2 - h) * k / 2.0;
        }
        // All three at the same rate, so the point under the cursor stays put on the way as well.
        let (e, a, g) = (1.0 - (-dt * 20.0).exp(), self.at, self.goal);
        let near = (a.k - g.k).abs() * w.max(h) < 0.5 && (a.x - g.x).abs() < 0.5 && (a.y - g.y).abs() < 0.5;
        self.moving = !near;
        self.at = if near { g } else { Place { k: a.k + (g.k - a.k) * e, x: a.x + (g.x - a.x) * e, y: a.y + (g.y - a.y) * e } };
    }
    /// The next picture is a part of this one, and starts out where that part is.
    pub fn carry(&mut self, from: (f32, f32)) {
        (self.at.x, self.at.y) = self.at.to_view(from);
        self.carried = true;
    }
    pub fn fit(&mut self) {
        self.zoom = None;
    }
    pub fn actual(&mut self, one: f32) {
        self.zoom = Some(one);
    }
    pub fn fitted(&self) -> bool {
        self.zoom.is_none()
    }
    fn zoom_at(&mut self, p: (f32, f32), by: f32) {
        let under = self.goal.to_pic(p);
        let k = self.goal.k * by;
        self.zoom = Some(k);
        // The point under the cursor stays put.
        let keep = 1.0 - 1.0 / by;
        self.mid = (self.mid.0 + (under.0 - self.mid.0) * keep, self.mid.1 + (under.1 - self.mid.1) * keep);
    }
    pub fn step(&mut self, mid: (f32, f32), by: f32) {
        self.zoom_at(mid, by);
    }
    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.shift(dx, dy);
        self.hand = true;
    }
    fn shift(&mut self, dx: f32, dy: f32) {
        if self.zoom.is_none() {
            self.zoom = Some(self.goal.k);
        }
        self.mid = (self.mid.0 - dx / self.goal.k, self.mid.1 - dy / self.goal.k);
    }
    /// Wheel, Ctrl+wheel and middle-button dragging. `pos` is the mouse in view units.
    pub fn message(&mut self, m: u32, w: WPARAM, l: LPARAM, scale: f32, pos: (f32, f32)) -> bool {
        let here = ((l.0 as i16) as f32 / scale, ((l.0 >> 16) as i16) as f32 / scale);
        match m {
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let d = ((w.0 >> 16) as i16) as f32 / 120.0;
                if m == WM_MOUSEHWHEEL {
                    self.shift(-d * 60.0, 0.0);
                } else if (w.0 & 0x0008 != 0) != self.wheel_zooms {
                    self.zoom_at(pos, 1.2f32.powf(d));
                } else if w.0 & 0x0004 != 0 {
                    self.shift(d * 60.0, 0.0);
                } else {
                    self.shift(0.0, d * 60.0);
                }
                true
            }
            WM_MBUTTONDOWN => {
                self.drag = Some(here);
                true
            }
            WM_MBUTTONUP => {
                self.drag = None;
                true
            }
            WM_MOUSEMOVE => {
                if w.0 & 0x0010 == 0 {
                    self.drag = None;
                }
                if let Some(d) = self.drag {
                    self.pan(here.0 - d.0, here.1 - d.1);
                    self.drag = Some(here);
                }
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zooming_keeps_the_point_under_the_cursor() {
        let mut c = Canvas { still: true, ..Default::default() };
        let area = r(0.0, 0.0, 800.0, 600.0);
        c.layout(area, 4000.0, 3000.0, 1.0);
        assert!((c.at.k - 0.2).abs() < 1e-4 && c.fitted());
        let before = c.at.to_pic((300.0, 200.0));
        c.zoom_at((300.0, 200.0), 2.0);
        c.layout(area, 4000.0, 3000.0, 1.0);
        let after = c.at.to_pic((300.0, 200.0));
        assert!((before.0 - after.0).abs() < 3.0 && (before.1 - after.1).abs() < 3.0, "{before:?} {after:?}");
    }
    #[test]
    fn small_pictures_stay_centred_and_unscaled() {
        let mut c = Canvas::default();
        c.layout(r(0.0, 50.0, 800.0, 600.0), 100.0, 40.0, 1.0);
        assert!(c.at == Place { k: 1.0, x: 350.0, y: 330.0 });
    }
}
