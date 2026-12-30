//! How things move in the smooth look: springs that keep their speed when they get a new target, and the
//! curves and times smooth uses.
//!
//! The numbers come from smooth's `motion` and `compose` crates (https://github.com/fursonek/smooth),
//! Copyright (c) 2026 Smooth contributors, MIT License. Rewritten for Hookshot on 2026-12-30.

/// How fast a spring is, and how soon it calms down (1 never swings past its target).
pub type Spring = (f32, f32);
/// Selection marks, dragged things, anything that follows.
pub const FOLLOW: Spring = (22.0, 0.82);
/// Going back over the edge of the screen.
pub const SINK: Spring = (18.0, 1.0);
/// Letting go after a press.
pub const BOUNCE: Spring = (25.0, 0.42);
/// The tilt of something that hangs on the pointer.
pub const SWING: Spring = (13.0, 0.5);
/// Highlights that move on, and presses.
pub const FEEDBACK: Spring = (32.0, 1.0);
/// One line of text giving way to the next.
pub const VERSE: Spring = (11.0, 0.85);
/// Coming in over the edge of the screen. `near`: how close the pointer is, from 0 to 1.
pub fn emerge(near: f32) -> Spring {
    (23.0 + 4.0 * near, 0.78 - 0.24 * near)
}
/// Before it sinks it rises a little: its speed at the start, in ways per second.
pub fn run_up(near: f32) -> f32 {
    SINK.0 * (0.36 + 0.22 * near)
}

// Seconds.
pub const CONTENT_IN: f32 = 0.15;
pub const CONTENT_OUT: f32 = 0.08;
pub const POPOVER: f32 = 0.14;
pub const LEAVE: f32 = 0.112;
pub const SINKING: f32 = 0.26;
pub const BLOOM: f32 = 0.42;
pub const FLIGHT: f32 = 0.56;
pub const LINE_OUT: f32 = 0.24;
/// From one look to the other.
pub const MORPH: f32 = 0.62;

/// Where a spring is `t` seconds after it was at `x` with speed `v`. Exact, however long a frame took.
pub fn spring(x: f32, v: f32, to: f32, (w, z): Spring, t: f32) -> (f32, f32) {
    let (d, fall) = (x - to, (-z * w * t).exp());
    if z >= 1.0 {
        let b = v + w * d;
        let at = (d + b * t) * fall;
        return (to + at, b * fall - w * at);
    }
    let f = w * (1.0 - z * z).sqrt();
    let b = (v + z * w * d) / f;
    let (sin, cos) = (f * t).sin_cos();
    let at = fall * (d * cos + b * sin);
    (to + at, fall * f * (b * cos - d * sin) - z * w * at)
}

/// A value on a spring.
#[derive(Clone, Copy, Default)]
pub struct Moving {
    pub x: f32,
    pub v: f32,
}
impl Moving {
    pub fn at(x: f32) -> Moving {
        Moving { x, v: 0.0 }
    }
    /// Move on for `t` seconds. `small` is a distance nobody can see. True while it isn't there yet.
    pub fn go(&mut self, to: f32, on: Spring, t: f32, small: f32) -> bool {
        (self.x, self.v) = spring(self.x, self.v, to, on, t);
        if (self.x - to).abs() < small && self.v.abs() < small * on.0 {
            *self = Moving::at(to);
        }
        self.x != to
    }
}

/// The popup as a drop that is pulled out of the edge of the screen. Its front shoots ahead, its back holds on
/// to the edge for a moment and then snaps after it, and it widens on the way. Hookshot's own.
#[derive(Clone, Copy)]
pub struct Magnet {
    front: Moving,
    back: Moving,
    wide: Moving,
    t: f32,
    leaving: bool,
}
impl Magnet {
    pub fn new(there: bool) -> Magnet {
        let at = Moving::at(there as u8 as f32);
        Magnet { front: at, back: at, wide: at, t: 0.0, leaving: false }
    }
    pub fn there(&self) -> bool {
        self.front.x == 1.0 && self.back.x == 1.0 && self.wide.x == 1.0
    }
    /// How much of its size it has, from 0 to 1.
    pub fn grown(&self) -> f32 {
        self.front.x.min(self.back.x).min(self.wide.x).clamp(0.0, 1.0)
    }
    /// One step further. Returns how visible it is; 0 once it is back in the edge.
    pub fn go(&mut self, leaving: bool, swings: bool, dt: f32) -> f32 {
        if self.leaving != leaving {
            (self.leaving, self.t) = (leaving, 0.0);
        }
        self.t += dt;
        let on = |w: f32, z: f32| (w, if swings { z } else { 1.0 });
        if leaving {
            self.back.go(0.0, (36.0, 1.0), dt, 0.001);
            self.wide.go(0.0, (24.0, 1.0), dt, 0.001);
            // The front lets go last.
            if self.t > 0.04 {
                self.front.go(0.0, (27.0, 1.0), dt, 0.001);
            }
            return if self.front.x < 0.02 { 0.0 } else { (self.front.x * 5.0).min(1.0) };
        }
        self.front.go(1.0, on(31.0, 0.68), dt, 0.001);
        if self.t > 0.045 {
            self.back.go(1.0, on(29.0, 0.74), dt, 0.001);
        }
        self.wide.go(1.0, on(25.0, 0.72), dt, 0.001);
        (self.t / 0.04).min(1.0)
    }
    /// Its left, top, right and bottom now. `home` is where it belongs, `edge` where the screen ends on that side,
    /// `thin` how far it sticks out at first.
    pub fn shape(&self, home: [f32; 4], side: Side, edge: f32, thin: f32) -> [f32; 4] {
        let mix = |a: f32, b: f32, k: f32| a + (b - a) * k;
        let [l, t, r, b] = home;
        // Along the way: `in_` points from the edge into the screen.
        let (near, far, lo, hi) = match side {
            Side::Left => (l, r, t, b),
            Side::Right => (r, l, t, b),
            Side::Top => (t, b, l, r),
            Side::Bottom => (b, t, l, r),
        };
        let in_ = (far - near).signum();
        let long = (far - near).abs();
        let front = mix(edge + in_ * thin, far, self.front.x);
        let back = mix(edge, near, self.back.x);
        // Never thinner than at first, and it can only stretch so far.
        let size = ((front - back) * in_).clamp(thin.min(long), long * 1.35);
        let back = front - in_ * size;
        let mid = (lo + hi) / 2.0;
        let half = (hi - lo) / 2.0 * mix(0.3, 1.0, self.wide.x);
        let (a, z) = (front.min(back), front.max(back));
        match side {
            Side::Left | Side::Right => [a, mid - half, z, mid + half],
            Side::Top | Side::Bottom => [mid - half, a, mid + half, z],
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// A curve like the ones in CSS, from (0,0) to (1,1).
pub fn bezier((x1, y1): (f32, f32), (x2, y2): (f32, f32), x: f32) -> f32 {
    if x <= 0.0 || x >= 1.0 {
        return x.clamp(0.0, 1.0);
    }
    let on = |a: f32, b: f32, t: f32| ((1.0 - 3.0 * b + 3.0 * a) * t + (3.0 * b - 6.0 * a)) * t * t + 3.0 * a * t;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..18 {
        let t = (lo + hi) / 2.0;
        if on(x1, x2, t) < x { lo = t } else { hi = t }
    }
    on(y1, y2, (lo + hi) / 2.0)
}
/// Fast, then settling: how nearly everything arrives.
pub fn ease(x: f32) -> f32 {
    bezier((0.16, 1.0), (0.3, 1.0), x)
}
/// Stays for a moment before it fades.
pub fn leave(x: f32) -> f32 {
    bezier((0.4, 0.0), (0.85, 1.0), x)
}

type Curve = ((f32, f32), (f32, f32));
fn keys(k: f32, start: f32, list: &[(f32, f32, Curve)]) -> f32 {
    let mut from = (0.0, start);
    for &(at, x, (a, b)) in list {
        if k < at {
            return from.1 + (x - from.1) * bezier(a, b, (k - from.0) / (at - from.0));
        }
        from = (at, x);
    }
    from.1
}
/// An icon jumps: how high it is (1 at the top), how wide and how tall. `k` goes from 0 to 1.
pub fn hop(k: f32) -> (f32, f32, f32) {
    const UP: Curve = ((0.2, 0.75), (0.45, 1.0));
    const FALL: Curve = ((0.55, 0.0), (0.8, 0.25));
    (
        keys(k, 0.0, &[(0.08, 0.0, FALL), (0.36, 1.0, UP), (0.64, 0.0, FALL), (0.80, 0.16, UP), (1.0, 0.0, FALL)]),
        keys(k, 1.0, &[(0.08, 1.08, FALL), (0.24, 0.95, UP), (0.60, 0.98, FALL), (0.70, 1.10, UP), (1.0, 1.0, UP)]),
        keys(k, 1.0, &[(0.08, 0.88, FALL), (0.24, 1.07, UP), (0.60, 1.02, FALL), (0.70, 0.88, UP), (1.0, 1.0, UP)]),
    )
}
/// A picture flies on a curve: how far it is across, how far down, its size between 0.7 (just appeared),
/// 1 and `small`, and how visible it is.
pub fn fly(k: f32, small: f32) -> (f32, f32, f32, f32) {
    let on = ((k - 0.24) / 0.76).max(0.0);
    let side = bezier((0.5, 0.0), (0.3, 1.0), on);
    let down = bezier((0.6, -0.12), (0.45, 1.0), on);
    let size = if k < 0.24 { 0.7 + 0.3 * bezier((0.2, 0.9), (0.3, 1.0), k / 0.24) } else { 1.0 + (small - 1.0) * side };
    (side, down, size, (k / 0.12).min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn springs_arrive_and_do_not_care_about_frames() {
        for on in [FOLLOW, SINK, BOUNCE, SWING, FEEDBACK, VERSE, emerge(0.0), emerge(1.0)] {
            let whole = spring(0.0, 3.0, 1.0, on, 0.12);
            let steps = (0..12).fold((0.0, 3.0), |(x, v), _| spring(x, v, 1.0, on, 0.01));
            assert!((whole.0 - steps.0).abs() < 1e-3 && (whole.1 - steps.1).abs() < 2e-2, "{on:?}");
            assert!((spring(0.0, 0.0, 1.0, on, 3.0).0 - 1.0).abs() < 1e-3);
            // A frame that took far too long, or animations that are off.
            assert_eq!(spring(5.0, 9.0, 1.0, on, 1000.0), (1.0, 0.0));
        }
        let top = |on| (0..200).map(|n| spring(0.0, 0.0, 1.0, on, n as f32 * 0.005).0).fold(0.0, f32::max);
        assert!(top(BOUNCE) > 1.15 && top(FEEDBACK) <= 1.0);
        let mut m = Moving::at(0.0);
        let n = (0..500).take_while(|_| m.go(1.0, FOLLOW, 0.016, 0.001)).count();
        assert!(n < 60 && m.x == 1.0);
    }
    #[test]
    fn a_magnetic_popup_leaves_the_edge_and_goes_back() {
        let home = [1500.0, 900.0, 1900.0, 1020.0];
        for (side, edge) in [(Side::Right, 1920.0), (Side::Bottom, 1032.0), (Side::Left, 0.0), (Side::Top, 0.0)] {
            for swings in [true, false] {
                let mut m = Magnet::new(false);
                let a = m.shape(home, side, edge, 10.0);
                let touches = match side { Side::Left => a[0], Side::Right => a[2], Side::Top => a[1], Side::Bottom => a[3] };
                assert!((touches - edge).abs() < 0.01 && (a[2] - a[0]) * (a[3] - a[1]) < 1500.0, "{side:?} {a:?}");
                let mut n = 0;
                while !m.there() {
                    assert!(m.go(false, swings, 0.008) > 0.0 && n < 90, "{side:?}");
                    let a = m.shape(home, side, edge, 10.0);
                    assert!(a[2] - a[0] >= 9.9 && a[3] - a[1] >= 9.9 && a[2] - a[0] <= 541.0 && a[3] - a[1] <= 163.0, "{side:?} {a:?}");
                    n += 1;
                }
                assert_eq!(m.shape(home, side, edge, 10.0), home);
                let gone = (0..90).take_while(|_| m.go(true, swings, 0.008) > 0.0).count();
                assert!(gone < 40, "{gone}");
            }
        }
        // Animations that are off.
        let mut m = Magnet::new(false);
        m.go(false, true, 1000.0);
        assert!(m.there() && m.go(true, true, 1000.0) == 0.0);
    }
    #[test]
    fn curves_and_keyframes_start_and_end_where_they_should() {
        assert_eq!((ease(0.0), ease(1.0), leave(-1.0), leave(2.0)), (0.0, 1.0, 0.0, 1.0));
        assert!(ease(0.3) > 0.8 && leave(0.3) < 0.2);
        assert!((bezier((0.25, 0.25), (0.75, 0.75), 0.4) - 0.4).abs() < 1e-3);
        assert_eq!((hop(0.0), hop(1.0)), ((0.0, 1.0, 1.0), (0.0, 1.0, 1.0)));
        assert!((hop(0.36).0 - 1.0).abs() < 1e-3);
        let (a, b) = (fly(0.0, 0.2), fly(1.0, 0.2));
        assert!(a.3 == 0.0 && (a.2 - 0.7).abs() < 1e-3 && b.0 == 1.0 && b.1 == 1.0 && (b.2 - 0.2).abs() < 1e-3);
    }
}
