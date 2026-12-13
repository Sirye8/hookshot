//! What the editor draws: single marks, and the picture they sit on.
use crate::{config::BlurStyle, gfx::*};
use Tool::*;
use std::{cell::RefCell, rc::Rc};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

pub type P = (f32, f32);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Move,
    Crop,
    Pen,
    Marker,
    Arrow,
    Line,
    Box,
    Ellipse,
    Text,
    Step,
    Blur,
    Eraser,
}

/// One drawing. Coordinates are pixels of the picture.
#[derive(Clone)]
pub struct Mark {
    pub tool: Tool,
    pub pts: Vec<P>,
    pub color: Rgba,
    pub size: f32,
    /// Opacity of the highlighter.
    pub alpha: f32,
    pub smooth: bool,
    pub fill: bool,
    pub label: bool,
    pub text: String,
    /// Measured size of the text.
    pub dims: P,
    pub blur: (BlurStyle, f32),
    pub cells: RefCell<Option<ID2D1Bitmap1>>,
}

pub fn rect(a: P, b: P) -> R {
    r(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
}
pub fn grown(a: R, d: f32) -> R {
    r(a.x - d, a.y - d, a.w + 2.0 * d, a.h + 2.0 * d)
}
/// Distance from a point to a line between two others.
fn near(p: P, a: P, b: P) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let k = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    (p.0 - a.0 - dx * k).hypot(p.1 - a.1 - dy * k)
}
pub fn readable(on: Rgba) -> Rgba {
    Rgba::hex(if on.luma() > 0.36 { 0x111214 } else { 0xFFFFFF })
}

const WIDE: f32 = 60_000.0;

impl Mark {
    /// Marks that are a rectangle between two corners.
    pub fn boxed(&self) -> bool {
        matches!(self.tool, Box | Ellipse | Blur)
    }
    fn font(&self) -> Ts {
        Ts { top: true, ..ts((10.0 + self.size * 3.5).round(), 600) }
    }
    fn radius(&self) -> f32 {
        9.0 + self.size * 2.0
    }
    pub fn width(&self) -> f32 {
        if self.tool == Marker { self.size * 4.0 + 8.0 } else { self.size }
    }
    pub fn bounds(&self) -> R {
        let p = self.pts[0];
        match self.tool {
            Text => grown(r(p.0, p.1, self.dims.0, self.dims.1), 6.0),
            Step => grown(r(p.0, p.1, 0.0, 0.0), self.radius()),
            _ => {
                let lo = self.pts.iter().fold(p, |a, q| (a.0.min(q.0), a.1.min(q.1)));
                let hi = self.pts.iter().fold(p, |a, q| (a.0.max(q.0), a.1.max(q.1)));
                rect(lo, hi)
            }
        }
    }
    /// Would a click here mean this mark?
    pub fn hit(&self, p: P, slack: f32) -> bool {
        let d = self.width() / 2.0 + slack;
        let a = self.bounds();
        match self.tool {
            Text | Step | Blur => grown(a, slack / 2.0).has(p.0, p.1),
            Box | Ellipse if self.fill => grown(a, slack).has(p.0, p.1),
            Box => grown(a, d).has(p.0, p.1) && !(a.w > 2.0 * d && a.h > 2.0 * d && a.inset(d).has(p.0, p.1)),
            Ellipse => {
                let (cx, cy) = a.mid();
                let (rx, ry) = ((a.w / 2.0).max(1.0), (a.h / 2.0).max(1.0));
                let k = ((p.0 - cx) / rx).hypot((p.1 - cy) / ry);
                (k - 1.0).abs() * rx.min(ry) < d
            }
            _ if self.pts.len() == 1 => (p.0 - self.pts[0].0).hypot(p.1 - self.pts[0].1) < d,
            _ => self.pts.windows(2).any(|q| near(p, q[0], q[1]) < d),
        }
    }
    pub fn moved(&self, dx: f32, dy: f32) -> Mark {
        let mut m = self.clone();
        m.pts.iter_mut().for_each(|p| *p = (p.0 + dx, p.1 + dy));
        m.cells.take();
        m
    }
    /// Too small to have been meant as a drawing.
    pub fn empty(&self) -> bool {
        match self.tool {
            Text => self.text.trim().is_empty(),
            Arrow | Line | Box | Ellipse | Blur => {
                let a = self.bounds();
                a.w < 3.0 && a.h < 3.0
            }
            _ => false,
        }
    }

    // ---- text ----

    pub fn measure(&mut self, s: &Surface) {
        if self.tool == Text {
            // A line break at the very end still needs room for the next line.
            let t = if self.text.is_empty() || self.text.ends_with('\n') { format!("{} ", self.text) } else { self.text.clone() };
            self.dims = s.measure(&t, self.font(), WIDE);
        }
    }
    /// Where the caret stands when `n` letters are before it.
    pub fn caret_box(&self, s: &Surface, n: usize) -> R {
        let before: String = self.text.chars().take(n).collect();
        let high = self.dims.1 / self.text.split('\n').count() as f32;
        let x = s.measure(before.rsplit('\n').next().unwrap_or(""), self.font(), WIDE).0;
        r(self.pts[0].0 + x, self.pts[0].1 + before.matches('\n').count() as f32 * high, 0.0, high)
    }
    /// The gap between two letters closest to a point.
    pub fn caret_at(&self, s: &Surface, p: P) -> usize {
        let lines: Vec<&str> = self.text.split('\n').collect();
        let high = (self.dims.1 / lines.len() as f32).max(1.0);
        let n = (((p.1 - self.pts[0].1) / high).max(0.0) as usize).min(lines.len() - 1);
        let before = lines[..n].iter().map(|l| l.chars().count() + 1).sum::<usize>();
        let off = |k: usize| (self.caret_box(s, before + k).x - p.0).abs();
        let k = (0..=lines[n].chars().count()).min_by(|a, b| off(*a).total_cmp(&off(*b)));
        before + k.unwrap_or(0)
    }

    // ---- drawing ----

    pub fn paint(&self, s: &Surface, base: &Pixels, number: usize) {
        let (c, a) = (self.color, self.bounds());
        match self.tool {
            Pen | Line => s.path(&self.pts, self.width(), c, self.smooth && self.tool == Pen),
            Marker => s.path(&self.pts, self.width(), c.alpha(self.alpha), self.smooth),
            Arrow => {
                let (from, to) = (self.pts[0], self.pts[1]);
                let long = (to.0 - from.0).hypot(to.1 - from.1);
                let head = (self.size * 3.5 + 8.0).min(long * 0.6);
                let at = (to.1 - from.1).atan2(to.0 - from.0);
                let side = |d: f32| (to.0 - head * (at + d).cos(), to.1 - head * (at + d).sin());
                s.path(&[from, to], self.size, c, false);
                s.path(&[side(0.52), to, side(-0.52)], self.size, c, false);
            }
            Box if self.fill => s.fill(a, self.size.min(6.0), c),
            Box => s.stroke(grown(a, self.size / 2.0), self.size * 1.5, c, self.size),
            Ellipse if self.fill => s.oval(a, c),
            Ellipse => s.ellipse(a, c, self.size),
            Text => {
                if self.label {
                    s.fill(a, 5.0, c);
                }
                let ink = if self.label { readable(c) } else { c };
                if let Ok(l) = s.gfx.layout(&self.text, self.font(), WIDE, WIDE) {
                    s.laid(&l, self.pts[0].0, self.pts[0].1, ink);
                }
            }
            Step => {
                let ((x, y), rad) = (self.pts[0], self.radius());
                s.circle(x, y, rad + (rad * 0.12).max(1.5), readable(c).alpha(0.9));
                s.circle(x, y, rad, c);
                let n = number.to_string();
                let size = rad * if n.len() > 2 { 0.85 } else { 1.1 };
                s.text(&n, grown(r(x, y, 0.0, 0.0), rad + 20.0), ts(size.round(), 700).center(), readable(c));
            }
            Blur => {
                let (x0, y0) = (a.x.max(0.0).floor(), a.y.max(0.0).floor());
                let (x1, y1) = (a.right().min(base.w as f32).ceil(), a.bottom().min(base.h as f32).ceil());
                if x1 <= x0 || y1 <= y0 {
                    return;
                }
                let a = r(x0, y0, x1 - x0, y1 - y0);
                if self.blur.0 == BlurStyle::Solid {
                    return s.fill(a, 0.0, c);
                }
                let mut b = self.cells.borrow_mut();
                if b.is_none() {
                    *b = s.bitmap(&base.cells(a, self.blur.1)).ok();
                }
                match &*b {
                    Some(b) if self.blur.0 == BlurStyle::Pixels => s.blocks(b, a),
                    Some(b) => {
                        s.clip(a);
                        s.image(b, a, 1.0);
                        s.unclip();
                    }
                    // Never show what was meant to be hidden.
                    None => s.fill(a, 0.0, c),
                }
            }
            Move | Crop | Eraser => {}
        }
    }
}

/// A whole state of the picture. Cheap to copy, so undo just keeps the old ones.
#[derive(Clone)]
pub struct Doc {
    pub base: Rc<Pixels>,
    pub marks: Vec<Rc<Mark>>,
}
impl Doc {
    pub fn area(&self) -> R {
        r(0.0, 0.0, self.base.w as f32, self.base.h as f32)
    }
    pub fn steps(&self) -> usize {
        self.marks.iter().filter(|m| m.tool == Step).count()
    }
    /// `sharp` shows single pixels, for when the picture is enlarged a lot.
    pub fn paint(&self, s: &Surface, bitmap: &ID2D1Bitmap1, first: usize, sharp: bool) {
        if sharp { s.blocks(bitmap, self.area()) } else { s.image(bitmap, self.area(), 1.0) }
        let mut n = first;
        for m in &self.marks {
            m.paint(s, &self.base, n);
            n += (m.tool == Step) as usize;
        }
    }
    pub fn cropped(&self, a: R) -> Doc {
        let (x, y) = ((a.x.max(0.0) as u32).min(self.base.w - 1), (a.y.max(0.0) as u32).min(self.base.h - 1));
        let (w, h) = ((a.w as u32).clamp(1, self.base.w - x), (a.h as u32).clamp(1, self.base.h - y));
        Doc {
            base: Rc::new(self.base.crop(x, y, w, h)),
            marks: self.marks.iter().map(|m| Rc::new(m.moved(-(x as f32), -(y as f32)))).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mark(tool: Tool, pts: &[P]) -> Mark {
        Mark {
            tool,
            pts: pts.to_vec(),
            color: Rgba::hex(0xFF0000),
            size: 4.0,
            alpha: 0.4,
            smooth: true,
            fill: false,
            label: false,
            text: String::new(),
            dims: (0.0, 0.0),
            blur: (BlurStyle::Pixels, 10.0),
            cells: RefCell::new(None),
        }
    }
    #[test]
    fn clicks_find_lines_and_edges_but_not_empty_middles() {
        let b = mark(Box, &[(100.0, 100.0), (20.0, 20.0)]);
        assert!(b.hit((20.0, 60.0), 4.0) && !b.hit((60.0, 60.0), 4.0) && !b.hit((120.0, 60.0), 4.0));
        let e = mark(Ellipse, &[(0.0, 0.0), (100.0, 50.0)]);
        assert!(e.hit((100.0, 25.0), 4.0) && !e.hit((50.0, 25.0), 4.0) && !e.hit((1.0, 1.0), 4.0));
        let l = mark(Arrow, &[(0.0, 0.0), (100.0, 100.0)]);
        assert!(l.hit((50.0, 52.0), 4.0) && !l.hit((80.0, 20.0), 4.0));
        assert!(mark(Line, &[(5.0, 5.0), (6.0, 6.0)]).empty() && !l.empty());
    }
    #[test]
    fn cropping_moves_drawings_along() {
        let base = Rc::new(Pixels { w: 10, h: 10, data: vec![0; 400] });
        let d = Doc { base, marks: vec![Rc::new(mark(Line, &[(5.0, 5.0), (9.0, 9.0)]))] };
        let c = d.cropped(r(2.0, 3.0, 50.0, 4.0));
        assert_eq!(((c.base.w, c.base.h), c.marks[0].pts[0]), ((8, 4), (3.0, 2.0)));
    }
}
