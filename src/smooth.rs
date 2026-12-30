//! The optional smooth look: the colours, shapes and motion of smooth, a replacement for the Windows
//! taskbar (https://github.com/fursonek/smooth), drawn with Hookshot's own controls.
//!
//! The colour formulas, the shadow and the way an accent is found in a wallpaper come from smooth's
//! `shapes` and `compose` crates, Copyright (c) 2026 Smooth contributors, MIT License. Rewritten for
//! Hookshot on 2026-12-30.
use crate::{
    app,
    config::{Config, Material, SmAccent, SmAnim, SmBorder, SmGlass, SmSaving, SmSpeed, SmStyle, SmTheme},
    gfx::{self, Pixels, R, Rgba, Surface, r},
    motion::Spring,
    sys, theme,
    theme::Theme,
    win,
};
use std::{
    borrow::Cow,
    path::PathBuf,
    sync::Mutex,
    time::SystemTime,
};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Com::*, Power::*},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows::core::*;

/// What the smooth look needs besides the usual colours.
#[derive(Clone, Copy, PartialEq)]
pub struct Smooth {
    pub glass: SmGlass,
    /// 1 for round corners, 0 for square ones.
    pub round: f32,
    pub shadow: f32,
    pub tint: (Rgba, Rgba),
    pub rim: (Rgba, Rgba),
    pub solid: Rgba,
    pub track: Rgba,
    pub well: Rgba,
    pub lifted: Rgba,
    pub faint: Rgba,
    pub speed: f32,
    pub springy: bool,
    /// No movement at all.
    pub still: bool,
    /// Long lines pass by.
    pub marquee: bool,
    /// How much icons grow under the pointer; 1 when they don't.
    pub growth: f32,
    pub hop: bool,
    pub edge_glow: bool,
    pub flight: bool,
    pub react: bool,
}
impl Smooth {
    /// The spring for this character: a calm one never swings past.
    pub fn on(&self, (w, z): Spring) -> Spring {
        (w, if self.springy { z } else { 1.0 })
    }
}

/// The colours smooth offers.
pub const ACCENTS: [(u32, &str); 9] = [
    (0x7AA2F7, "Blue"),
    (0xA78BFA, "Violet"),
    (0xF472B6, "Pink"),
    (0xFB7185, "Rose"),
    (0xFB923C, "Orange"),
    (0xFACC15, "Yellow"),
    (0x4ADE80, "Green"),
    (0x2DD4BF, "Teal"),
    (0xFFFFFF, "White"),
];

// ---- options ----

fn settings_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Smooth").join("config.toml"))
}
/// Is smooth on this PC, with settings to follow?
pub fn found() -> bool {
    settings_file().is_some_and(|p| p.exists())
}
/// Take over what smooth's settings file says about its look. The file is only ever read.
fn follow(c: &mut Config, toml: &str) {
    let mut section = "";
    for l in toml.lines().map(str::trim) {
        if let Some(s) = l.strip_prefix('[') {
            section = s.trim_end_matches(']');
            continue;
        }
        let Some((k, v)) = l.split_once('=') else { continue };
        let v = v.trim();
        let v = match v.strip_prefix('"') {
            Some(q) => q.split('"').next().unwrap_or(""),
            None => v.split('#').next().unwrap_or("").trim(),
        };
        let percent = |old: f32| v.parse::<f32>().map_or(old, |p| p / 100.0);
        if section == "bar" {
            let yes = v == "true";
            match k.trim() {
                "magnify" => c.sm_magnify = yes,
                "growth" => c.sm_growth = v.parse().unwrap_or(c.sm_growth),
                "hop" => c.sm_hop = yes,
                "edge_glow" => c.sm_edge_glow = yes,
                _ => {}
            }
        }
        if section != "look" {
            continue;
        }
        match (k.trim(), v) {
            ("theme", "dark") => c.sm_theme = SmTheme::Dark,
            ("theme", "light") => c.sm_theme = SmTheme::Light,
            ("theme", _) => c.sm_theme = SmTheme::Windows,
            ("glass", "wallpaper") => c.sm_glass = SmGlass::Wallpaper,
            ("glass", "solid") => c.sm_glass = SmGlass::Solid,
            ("glass", _) => c.sm_glass = SmGlass::Live,
            ("tint", _) => c.sm_tint = v.parse().unwrap_or(c.sm_tint),
            ("shadows", _) => c.sm_shadows = percent(c.sm_shadows),
            ("corners", _) => c.sm_corners = percent(c.sm_corners),
            ("border", "off") => c.sm_border = SmBorder::Off,
            ("border", "clear") => c.sm_border = SmBorder::Clear,
            ("border", _) => c.sm_border = SmBorder::Normal,
            ("saving", "always") => c.sm_saving = SmSaving::Always,
            ("saving", "never") => c.sm_saving = SmSaving::Never,
            ("saving", _) => c.sm_saving = SmSaving::Windows,
            ("accent", "windows") => c.sm_accent = SmAccent::Windows,
            ("accent", hex) => match u32::from_str_radix(hex.trim_start_matches('#'), 16) {
                Ok(n) if hex.len() == 7 => (c.sm_accent, c.sm_color) = (SmAccent::Custom, n),
                _ => c.sm_accent = SmAccent::Wallpaper,
            },
            ("font", _) => c.sm_font = v.into(),
            ("animations", "on") => c.sm_anim = SmAnim::On,
            ("animations", "off") => c.sm_anim = SmAnim::Off,
            ("animations", _) => c.sm_anim = SmAnim::Windows,
            ("style", "calm") => c.sm_style = SmStyle::Calm,
            ("style", _) => c.sm_style = SmStyle::Springy,
            ("speed", "relaxed") => c.sm_speed = SmSpeed::Relaxed,
            ("speed", "snappy") => c.sm_speed = SmSpeed::Snappy,
            ("speed", _) => c.sm_speed = SmSpeed::Normal,
            ("marquee", _) => c.sm_marquee = v == "true",
            ("album_colour", _) => c.sm_album = v == "true",
            _ => {}
        }
    }
}
/// The options that count: ours, or smooth's own if we follow it.
pub fn options(c: &Config) -> Cow<'_, Config> {
    if !c.sm_follow {
        return Cow::Borrowed(c);
    }
    let Some(text) = settings_file().and_then(|p| std::fs::read_to_string(p).ok()) else { return Cow::Borrowed(c) };
    let mut c = c.clone();
    follow(&mut c, &text);
    Cow::Owned(c.sanitize())
}
fn saving(c: &Config) -> bool {
    match c.sm_saving {
        SmSaving::Always => true,
        SmSaving::Never => false,
        SmSaving::Windows => {
            let mut p = SYSTEM_POWER_STATUS::default();
            unsafe { GetSystemPowerStatus(&mut p) }.is_ok() && p.SystemStatusFlag == 1
        }
    }
}

// ---- colours ----

fn hsl(c: Rgba) -> (f32, f32, f32) {
    let (mx, mn) = (c.0.max(c.1).max(c.2), c.0.min(c.1).min(c.2));
    let (l, d) = ((mx + mn) / 2.0, mx - mn);
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let h = match () {
        _ if mx == c.0 => ((c.1 - c.2) / d).rem_euclid(6.0),
        _ if mx == c.1 => (c.2 - c.0) / d + 2.0,
        _ => (c.0 - c.1) / d + 4.0,
    };
    (h * 60.0, d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5), l)
}
fn from_hsl(h: f32, s: f32, l: f32) -> Rgba {
    let f = |n: f32| {
        let k = (n + h / 30.0).rem_euclid(12.0);
        l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    Rgba(f(0.0), f(8.0), f(4.0), 1.0)
}
/// Same colour, only lighter where it would be lost on dark glass.
fn readable(c: Rgba) -> Rgba {
    let back = Rgba::hex(0x131318);
    (0..16).fold(c, |c, _| if c.contrast(back) >= 5.0 { c } else { c.mix(Rgba::hex(0xFFFFFF), 0.08) })
}

/// `snip`: the colour of the picture the window is about, if there is one.
pub fn theme(c: &Config, snip: Option<Rgba>) -> Theme {
    let c = options(c);
    gfx::use_font(&c.sm_font);
    let dark = match c.sm_theme {
        SmTheme::Dark => true,
        SmTheme::Light => false,
        SmTheme::Windows => !theme::windows_is_light(),
    };
    let (white, black, ink) = (Rgba::hex(0xFFFFFF), Rgba::hex(0), Rgba::hex(0x101014));
    let mut accent = readable(match c.sm_accent {
        _ if c.sm_album && snip.is_some() => snip.unwrap_or_default(),
        SmAccent::Wallpaper => wallpaper_accent().unwrap_or(Rgba::hex(0x7AA2F7)),
        SmAccent::Windows => theme::windows_accent(),
        SmAccent::Custom => Rgba::hex(c.sm_color),
    });
    let h = hsl(accent).0;
    let (w, b) = (|a| white.alpha(a), |a| black.alpha(a));
    let (tint, solid);
    if dark {
        tint = (from_hsl(h, 0.16, 0.075).alpha(c.sm_tint), from_hsl(h, 0.20, 0.055).alpha((c.sm_tint + 0.08).min(0.97)));
        solid = from_hsl(h, 0.10, 0.09);
    } else {
        // White glass needs more body than black, or a dark wallpaper makes it look dirty.
        let k = 1.0 - (1.0 - c.sm_tint) * 0.62;
        let base = from_hsl(h, 0.30, 0.97);
        tint = (base.alpha(k), base.mix(from_hsl(h, 0.35, 0.9), 0.6).alpha((k + 0.06).min(0.97)));
        solid = from_hsl(h, 0.16, 0.95);
        while accent.contrast(white) < 4.5 {
            accent = accent.mix(black, 0.06);
        }
    }
    let rim = match c.sm_border {
        SmBorder::Off => (w(0.0), w(0.0)),
        SmBorder::Normal if dark => (w(0.16), w(0.048)),
        SmBorder::Normal => (w(0.7), w(0.21)),
        SmBorder::Clear if dark => (w(0.45), w(0.27)),
        SmBorder::Clear => (b(0.30), b(0.18)),
    };
    let calm = saving(&c);
    let springy = c.sm_style == SmStyle::Springy && !calm;
    let still = match c.sm_anim {
        SmAnim::Windows => !win::animations_on(),
        SmAnim::On => false,
        SmAnim::Off => true,
    };
    let glass = match c.sm_glass {
        _ if !theme::windows_transparency() => SmGlass::Solid,
        SmGlass::Live if calm => SmGlass::Wallpaper,
        g => g,
    };
    refresh(glass == SmGlass::Wallpaper, c.sm_accent == SmAccent::Wallpaper);
    let bg = tint.0.alpha(1.0);
    let text = Rgba::hex(if dark { 0xF6F6F8 } else { 0x16161A });
    Theme {
        dark,
        oled: false,
        bg,
        side: tint.1.alpha(1.0),
        panel: if dark { w(0.065) } else { w(0.46) },
        raised: solid.mix(white, if dark { 0.06 } else { 0.5 }),
        hover: if dark { w(0.065) } else { b(0.045) },
        press: if dark { w(0.05) } else { b(0.035) },
        line: if dark { w(0.09) } else { b(0.08) },
        edge: if dark { w(0.09) } else { b(0.08) },
        text,
        text2: if dark { w(0.66) } else { b(0.68) },
        accent,
        accent_text: accent.until_contrast(bg, text, 4.6),
        on_accent: if dark && accent.contrast(ink) >= accent.contrast(white) { ink } else { white },
        danger: Rgba::hex(if dark { 0xF87171 } else { 0xDC2626 }),
        good: Rgba::hex(if dark { 0x4ADE80 } else { 0x16A34A }),
        // Windows with a title bar get the closest thing Windows itself offers.
        material: match glass {
            SmGlass::Live => Material::Acrylic,
            SmGlass::Wallpaper => Material::Mica,
            SmGlass::Solid => Material::Solid,
        },
        opacity: tint.0.3,
        sm: Some(Smooth {
            glass,
            round: c.sm_corners,
            shadow: c.sm_shadows * if dark { 1.0 } else { 0.55 },
            tint,
            rim,
            solid,
            track: if dark { w(0.12) } else { b(0.08) },
            well: if dark { w(0.065) } else { b(0.055) },
            lifted: if dark { w(0.17) } else { w(0.88) },
            faint: if dark { w(0.48) } else { b(0.56) },
            speed: match c.sm_speed {
                SmSpeed::Relaxed => 0.72,
                SmSpeed::Normal => 1.0,
                SmSpeed::Snappy => 1.4,
            },
            springy,
            still,
            marquee: c.sm_marquee && !still && !calm,
            growth: if c.sm_magnify && !still { c.sm_growth } else { 1.0 },
            hop: c.sm_hop && springy && !still,
            edge_glow: c.sm_edge_glow && !still,
            flight: c.sm_flight && springy && !still,
            react: c.sm_react && !still,
        }),
        k: 1.0,
        shut: 0.0, still,
    }
}

// ---- the wallpaper ----

struct Wall {
    accent: Option<Rgba>,
    /// Each screen's rectangle and its blurred wallpaper at an eighth of the size.
    screens: Vec<(RECT, Pixels)>,
}
static WALL: Mutex<Option<Wall>> = Mutex::new(None);

fn wallpaper_accent() -> Option<Rgba> {
    WALL.lock().unwrap().as_ref()?.accent
}
/// Work out what the look needs from the wallpaper, on a thread of its own, and only when that changed.
fn refresh(glass: bool, accent: bool) {
    static SEEN: Mutex<(bool, bool, Option<SystemTime>)> = Mutex::new((false, false, None));
    let new = if glass || accent {
        // Windows keeps a copy of the picture it shows, also when a slideshow moves on.
        let file = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Microsoft\\Windows\\Themes\\TranscodedWallpaper"));
        (glass, accent, file.and_then(|f| std::fs::metadata(f).ok()?.modified().ok()).or(Some(SystemTime::UNIX_EPOCH)))
    } else {
        (false, false, None)
    };
    if std::mem::replace(&mut *SEEN.lock().unwrap(), new) == new {
        return;
    }
    if new.2.is_none() {
        *WALL.lock().unwrap() = None;
        return;
    }
    sys::aside(move || {
        let wall = look_at_wallpaper(glass).ok();
        // Drop the result if something changed meanwhile.
        if *SEEN.lock().unwrap() == new {
            *WALL.lock().unwrap() = wall;
            app::post(app::Ev::Retheme);
        }
    });
}
fn look_at_wallpaper(glass: bool) -> Result<Wall> {
    unsafe {
        let d: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        let mut w = Wall { accent: None, screens: vec![] };
        for n in 0..d.GetMonitorDevicePathCount()? {
            let id = d.GetMonitorDevicePathAt(n)?;
            let go = || -> Result<(RECT, Pixels)> {
                let a = d.GetMonitorRECT(PCWSTR(id.0))?;
                let path = d.GetWallpaper(PCWSTR(id.0))?;
                let bytes = std::fs::read(path.to_string().unwrap_or_default());
                CoTaskMemFree(Some(path.0 as _));
                let (sw, sh) = (((a.right - a.left) / 8).max(1) as u32, ((a.bottom - a.top) / 8).max(1) as u32);
                let p = match bytes {
                    Ok(b) => cover(&gfx::decode(&b, sw.max(sh) * 2)?.0, sw, sh),
                    Err(_) => {
                        // No picture, only a colour.
                        let c = d.GetBackgroundColor()?.0.to_le_bytes();
                        Pixels { w: sw, h: sh, data: [c[2], c[1], c[0], 255].repeat((sw * sh) as usize) }
                    }
                };
                Ok((a, p))
            };
            let got = go();
            CoTaskMemFree(Some(id.0 as _));
            let Ok((a, mut p)) = got else { continue };
            if w.accent.is_none() {
                w.accent = accent_of(&p);
            }
            if !glass {
                break;
            }
            (0..3).for_each(|_| blur(&mut p, 9));
            w.screens.push((a, p));
        }
        Ok(w)
    }
}
/// Cut to the shape of the screen, the way Windows fills it.
fn cover(p: &Pixels, w: u32, h: u32) -> Pixels {
    let k = (p.w as f32 / w as f32).min(p.h as f32 / h as f32);
    let (ox, oy) = ((p.w as f32 - w as f32 * k) / 2.0, (p.h as f32 - h as f32 * k) / 2.0);
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            data.extend(p.at(((ox + x as f32 * k) as u32).min(p.w - 1), ((oy + y as f32 * k) as u32).min(p.h - 1)));
        }
    }
    Pixels { w, h, data }
}
/// One box blur across and one down. Three rounds look like a soft, wide blur.
fn blur(p: &mut Pixels, rad: i32) {
    let (w, h) = (p.w as i32, p.h as i32);
    let mut line = |start: i32, step: i32, n: i32| {
        let at = |i: i32| ((start + i.clamp(0, n - 1) * step) * 4) as usize;
        let src: Vec<[u8; 4]> = (0..n).map(|i| p.data[at(i)..at(i) + 4].try_into().unwrap()).collect();
        let px = |i: i32| src[i.clamp(0, n - 1) as usize];
        let mut sum = [0i32; 4];
        (-rad..=rad).for_each(|i| (0..4).for_each(|c| sum[c] += px(i)[c] as i32));
        for i in 0..n {
            for c in 0..4 {
                p.data[at(i) + c] = (sum[c] / (2 * rad + 1)) as u8;
                sum[c] += px(i + rad + 1)[c] as i32 - px(i - rad)[c] as i32;
            }
        }
    };
    (0..h).for_each(|y| line(y * w, 1, w));
    (0..w).for_each(|x| line(x, w, h));
}
/// The hue covering the most of a picture, weighted towards colours that read as colours.
fn accent_of(p: &Pixels) -> Option<Rgba> {
    let mut bins = [(0f32, Rgba(0.0, 0.0, 0.0, 1.0)); 36];
    for q in p.data.chunks_exact(4) {
        let c = Rgba(q[2] as f32 / 255.0, q[1] as f32 / 255.0, q[0] as f32 / 255.0, 1.0);
        let (h, s, l) = hsl(c);
        let k = s * (1.0 - (2.0 * l - 1.0).abs()).powf(0.7);
        if k >= 0.06 {
            let b = &mut bins[(h / 10.0) as usize % 36];
            *b = (b.0 + k, Rgba(b.1.0 + c.0 * k, b.1.1 + c.1 * k, b.1.2 + c.2 * k, 1.0));
        }
    }
    let near = |i: usize| bins[i].0 + 0.6 * (bins[(i + 1) % 36].0 + bins[(i + 35) % 36].0);
    let (k, c) = bins[(0..36).max_by(|&a, &b| near(a).total_cmp(&near(b)))?];
    if k == 0.0 || k < (p.w * p.h) as f32 * 0.004 {
        return None;
    }
    let (h, s, l) = hsl(Rgba(c.0 / k, c.1 / k, c.2 / k, 1.0));
    Some(from_hsl(h, s.clamp(0.55, 0.85), l.clamp(0.58, 0.68)))
}

// ---- drawing ----

/// The glass of a borderless window: everything between what is behind it and its contents.
pub fn glass(s: &Surface, t: &Theme, h: HWND, a: R, rad: f32) {
    let Some(x) = &t.sm else { return s.fill(a, 0.0, t.backdrop(t.bg)) };
    if t.k < 1.0 {
        s.fill(a, rad, t.bg.alpha(t.shut.max(t.opacity * (1.0 - t.k))));
    }
    let behind = match x.glass {
        SmGlass::Live => s.is_glass(),
        SmGlass::Wallpaper if t.k < 0.5 => false,
        SmGlass::Wallpaper => s.wallpaper(a, rad, |first| {
            let mut b = RECT::default();
            unsafe { GetWindowRect(h, &mut b) }.ok()?;
            let wall = WALL.lock().unwrap();
            let (cx, cy) = ((b.left + b.right) / 2, (b.top + b.bottom) / 2);
            let (m, p) = wall.as_ref()?.screens.iter().find(|(m, _)| cx >= m.left && cx < m.right && cy >= m.top && cy < m.bottom)?;
            let k = s.scale;
            let at = r((m.left - b.left) as f32 / k, (m.top - b.top) as f32 / k, (m.right - m.left) as f32 / k, (m.bottom - m.top) as f32 / k);
            Some((first.then(|| p.clone()), at))
        }),
        SmGlass::Solid => false,
    };
    if !behind {
        s.fill(a, rad, x.solid.fade(t.k));
    }
    s.pour(a, rad, x.tint.0.fade(t.k), x.tint.1.fade(t.k));
}
/// The bright edge along the top of the glass. Goes on last.
pub fn rim(s: &Surface, t: &Theme, a: R, rad: f32) {
    if let Some(x) = &t.sm {
        s.edge(a, rad, x.rim.0.fade(t.k), x.rim.1.fade(t.k), 1.0 / s.scale);
    }
}

/// How dark the shadow is `d` units away from the edge.
fn shade(d: f32) -> f32 {
    let soft = (1.0 - (d / REACH + 0.12).clamp(0.0, 1.0)).powi(3) * 0.62;
    let tight = (1.0 - (d / (REACH * 0.22)).clamp(0.0, 1.0)).powi(2) * 0.30;
    soft + tight
}
const REACH: f32 = 34.0;
const DROP: f32 = 6.0;

/// The wide shadow around a piece of glass. A window of its own that clicks go straight through, so the
/// glass itself never catches a click meant for what is next to it.
#[derive(Default)]
pub struct Shadow {
    h: HWND,
    made: Option<(i32, i32, u32, u32)>,
    shown: Option<(i32, i32, u8)>,
}
impl Shadow {
    /// Back to right behind `over`.
    pub fn tuck(&self, over: HWND) {
        if !self.h.is_invalid() {
            unsafe {
                let _ = SetWindowPos(self.h, Some(over), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
    /// Keep it behind `over`, whose rectangle is `at` in pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn follow(&mut self, over: HWND, t: &Theme, at: (i32, i32, i32, i32), k: f32, rad: f32, opacity: f32, hidden: bool) {
        let strength = t.sm.map_or(0.0, |x| x.shadow);
        if strength <= 0.0 {
            return *self = Shadow::default();
        }
        unsafe {
            if self.h.is_invalid() {
                let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
                let Ok(h) = CreateWindowExW(ex, w!("STATIC"), None, WS_POPUP, 0, 0, 0, 0, None, None, Some(win::instance()), None) else {
                    return;
                };
                self.h = h;
                if hidden {
                    let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
                }
            }
            let (x, y, w, ht) = at;
            let pad = (REACH * k).round() as i32;
            let to = POINT { x: x - pad, y: y - pad + (DROP * k).round() as i32 };
            let alpha = (opacity.clamp(0.0, 1.0) * 255.0) as u8;
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let look = (w, ht, (rad * k * 16.0) as u32, (strength * 256.0) as u32);
            if self.made != Some(look) {
                let size = SIZE { cx: w + 2 * pad, cy: ht + 2 * pad };
                let screen = GetDC(None);
                let dc = CreateCompatibleDC(Some(screen));
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: size.cx,
                        biHeight: -size.cy,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                if let Ok(bmp) = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                    let px = std::slice::from_raw_parts_mut(bits as *mut u32, (size.cx * size.cy) as usize);
                    paint(px, size, (w as f32, ht as f32), rad * k, k, strength);
                    let old = SelectObject(dc, bmp.into());
                    let done = UpdateLayeredWindow(self.h, Some(screen), Some(&to), Some(&size), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
                    SelectObject(dc, old);
                    let _ = DeleteObject(bmp.into());
                    if done.is_ok() {
                        self.made = Some(look);
                    }
                }
                let _ = DeleteDC(dc);
                ReleaseDC(None, screen);
            } else if self.shown != Some((to.x, to.y, alpha)) {
                let _ = UpdateLayeredWindow(self.h, None, Some(&to), None, None, None, COLORREF(0), Some(&blend), ULW_ALPHA);
            } else {
                return;
            }
            let first = self.shown.replace((to.x, to.y, alpha)).is_none();
            let f = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | if first { SWP_SHOWWINDOW } else { SET_WINDOW_POS_FLAGS(0) };
            let _ = SetWindowPos(self.h, Some(over), 0, 0, 0, 0, f);
        }
    }
}
impl Drop for Shadow {
    fn drop(&mut self) {
        if !self.h.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.h);
            }
        }
    }
}
/// Black with a varying alpha, and nothing under the glass itself: there it would shine through.
fn paint(px: &mut [u32], size: SIZE, (w, h): (f32, f32), rad: f32, k: f32, strength: f32) {
    // The distance only depends on where a pixel is, so a table saves most of the arithmetic.
    let table: Vec<u32> = (0..=(REACH * k * 4.0) as usize).map(|d| ((shade(d as f32 / 4.0 / k) * strength).clamp(0.0, 1.0) * 255.0).round() as u32).collect();
    let rad = rad.min(w / 2.0).min(h / 2.0);
    let far = |x: f32, y: f32| {
        let (qx, qy) = (x.abs() - w / 2.0 + rad, y.abs() - h / 2.0 + rad);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad
    };
    let drop = (DROP * k).round();
    for (n, p) in px.iter_mut().enumerate() {
        let (x, y) = ((n as i32 % size.cx) as f32 + 0.5 - size.cx as f32 / 2.0, (n as i32 / size.cx) as f32 + 0.5 - size.cy as f32 / 2.0);
        let d = far(x, y);
        if d >= REACH * k {
            continue;
        }
        let a = table[((d.max(0.0) * 4.0) as usize).min(table.len() - 1)];
        // One pixel of soft edge against the glass.
        let hole = (far(x, y + drop) + 0.5).clamp(0.0, 1.0);
        *p = ((a as f32 * hole) as u32) << 24;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follows_the_settings_of_smooth() {
        let mut c = Config::default();
        follow(
            &mut c,
            "[general]\nsize = 90.0\ntheme = \"nope\"\n[look]\ntheme = \"dark\"\nglass = \"wallpaper\" # blur\ntint = 0.8\nshadows = 40.0\naccent = \"#a78bfa\"\nspeed = \"snappy\"\nstyle = \"calm\"\n[bar]\ntint = 0.1\n",
        );
        assert!(c.sm_theme == SmTheme::Dark && c.sm_glass == SmGlass::Wallpaper && c.sm_speed == SmSpeed::Snappy && c.sm_style == SmStyle::Calm);
        assert_eq!((c.sm_tint, c.sm_shadows, c.sm_accent, c.sm_color), (0.8, 0.4, SmAccent::Custom, 0xA78BFA));
        follow(&mut c, "[look]\naccent = \"\"\ntint = oops");
        assert!(c.sm_accent == SmAccent::Wallpaper && c.sm_tint == 0.8 && c.sm_marquee && c.sm_hop);
        follow(&mut c, "[look]\nmarquee = false\nalbum_colour = false\n[bar]\nmagnify = false # no\ngrowth = 1.65\nhop = false\nedge_glow = false\n[music]\nmarquee = true");
        assert!(!c.sm_marquee && !c.sm_album && !c.sm_magnify && !c.sm_hop && !c.sm_edge_glow && c.sm_growth == 1.65);
    }
    #[test]
    fn colours_survive_hsl_and_stay_readable() {
        for hex in [0x7AA2F7, 0xFB923C, 0x4ADE80, 0x000000, 0xFFFFFF, 0x123456] {
            let c = Rgba::hex(hex);
            let (h, s, l) = hsl(c);
            assert_eq!(from_hsl(h, s, l).to_hex(), hex);
            for m in [SmTheme::Dark, SmTheme::Light] {
                let c = Config { smooth: true, sm_follow: false, sm_theme: m, sm_accent: SmAccent::Custom, sm_color: hex, ..Default::default() };
                let t = theme(&c, None);
                assert!(t.text.contrast(t.bg) >= 7.0 && t.accent.contrast(t.on_accent) >= 4.5 && t.accent_text.contrast(t.bg) >= 4.5, "{hex:06X}");
            }
        }
    }
    #[test]
    fn a_blurred_wallpaper_keeps_its_colour() {
        let mut p = Pixels { w: 40, h: 30, data: [200u8, 60, 40, 255].repeat(1200) };
        blur(&mut p, 9);
        assert_eq!(p.at(0, 0), [200, 60, 40, 255]);
        let (h, ..) = hsl(accent_of(&p).unwrap());
        assert!((h - 232.0).abs() < 6.0, "{h}");
        assert!(accent_of(&Pixels { w: 2, h: 1, data: vec![90; 8] }).is_none());
    }
}
