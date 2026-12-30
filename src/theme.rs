//! Colour tokens for every theme, plus accent handling.
use crate::config::{AccentMode, Config, Material, ThemeId};
use crate::gfx::Rgba;
use crate::{motion, smooth::Smooth};
use std::time::Instant;
use windows::Win32::{Foundation::ERROR_SUCCESS, System::Registry::*};
use windows::core::{PCWSTR, w};

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub oled: bool,
    pub bg: Rgba,
    pub side: Rgba,
    pub panel: Rgba,
    pub raised: Rgba,
    pub hover: Rgba,
    pub press: Rgba,
    pub line: Rgba,
    pub edge: Rgba,
    pub text: Rgba,
    pub text2: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub on_accent: Rgba,
    pub danger: Rgba,
    pub good: Rgba,
    pub material: Material,
    pub opacity: f32,
    /// Set when the smooth look is on.
    pub sm: Option<Smooth>,
    /// How much of the smooth look there is: 0 or 1, and in between while one look turns into the other.
    pub k: f32,
    /// How closed windows are. Halfway through a change nothing shines through, so that Windows can
    /// swap what is behind them unseen.
    pub shut: f32,
    /// Nothing should move.
    pub still: bool,
}

fn reg_dword(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, path, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n))
    };
    (r == ERROR_SUCCESS).then_some(v)
}
const PERSONALIZE: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

pub fn windows_is_light() -> bool {
    reg_dword(PERSONALIZE, w!("AppsUseLightTheme")).unwrap_or(1) != 0
}
pub fn windows_transparency() -> bool {
    reg_dword(PERSONALIZE, w!("EnableTransparency")).unwrap_or(1) != 0
}
pub fn windows_accent() -> Rgba {
    // Stored as AABBGGRR.
    let v = reg_dword(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor")).unwrap_or(0xFFD47800);
    Rgba::hex(((v & 0xFF) << 16) | (v & 0xFF00) | ((v >> 16) & 0xFF))
}

pub const ACCENTS: &[(u32, &str)] = &[
    (0x3B82C4, "Blue"), (0x2A9D8F, "Teal"), (0x4C9A4E, "Green"), (0xC9922B, "Amber"),
    (0xD9663B, "Orange"), (0xCF4B5A, "Red"), (0xC2578F, "Pink"), (0x8867C6, "Violet"), (0x7A8290, "Grey"),
];

impl Theme {
    pub fn resolve(c: &Config, snip: Option<Rgba>) -> Theme {
        if c.smooth {
            return crate::smooth::theme(c, snip);
        }
        crate::gfx::use_font("");
        let id = match c.theme {
            ThemeId::System if windows_is_light() => ThemeId::Light,
            ThemeId::System => ThemeId::Dark,
            t => t,
        };
        // base, sidebar, text, own accent, dark
        let (bg, side, text, own, dark) = match id {
            ThemeId::Light => (0xF7F8F9, 0xEEF0F2, 0x1B1D20, 0x2F6FAE, false),
            ThemeId::Sand => (0xF6F1E7, 0xECE5D6, 0x2E2820, 0xA4622A, false),
            ThemeId::Oled => (0x000000, 0x000000, 0xF2F3F4, 0x6FA8DC, true),
            ThemeId::Midnight => (0x10172A, 0x0B1120, 0xE4E9F5, 0x7C9CF0, true),
            ThemeId::Forest => (0x131C18, 0x0E1512, 0xE3ECE6, 0x6DBB8A, true),
            ThemeId::Catppuccin => (0x1E1E2E, 0x181825, 0xCDD6F4, 0xCBA6F7, true),
            ThemeId::Plum => (0x1F1626, 0x17101D, 0xEFE6F3, 0xC58BE0, true),
            _ => (0x1F2022, 0x18191B, 0xF2F3F4, 0x6FA8DC, true),
        };
        let (bg, side, text) = (Rgba::hex(bg), Rgba::hex(side), Rgba::hex(text));
        let oled = id == ThemeId::Oled;
        let raw = match c.accent_mode {
            AccentMode::Windows => windows_accent(),
            AccentMode::Theme => Rgba::hex(own),
            AccentMode::Snip => snip.unwrap_or(Rgba::hex(own)),
            AccentMode::Custom => Rgba::hex(c.accent),
        };
        // A near-black accent on a dark theme (or white on light) would vanish: move it until it reads.
        let mut accent = raw.until_contrast(bg, text, 3.0);
        // White lettering looks right on a mid-tone accent in light themes; a touch darker makes it readable.
        let white = Rgba::hex(0xFFFFFF);
        if !dark && accent.contrast(white) >= 2.8 {
            accent = accent.until_contrast(white, Rgba::hex(0), 4.6);
        }
        let fg = |a: f32| text.alpha(a);
        Theme {
            dark, oled, bg, side, text,
            panel: if dark { Rgba(1.0, 1.0, 1.0, if oled { 0.055 } else { 0.045 }) } else { Rgba(1.0, 1.0, 1.0, 0.75) },
            raised: bg.mix(text, if oled { 0.09 } else { 0.07 }),
            hover: fg(0.08), press: fg(0.045),
            line: fg(if oled { 0.14 } else { 0.09 }), edge: fg(if oled { 0.2 } else { 0.14 }),
            text2: bg.mix(text, if dark { 0.70 } else { 0.68 }),
            accent,
            accent_text: raw.until_contrast(bg, text, 4.6),
            on_accent: if accent.contrast(Rgba::hex(0xFFFFFF)) >= 4.5 { Rgba::hex(0xFFFFFF) } else { Rgba::hex(0) },
            danger: Rgba::hex(if dark { 0xF0808A } else { 0xB3303C }),
            good: Rgba::hex(if dark { 0x7CCB92 } else { 0x23763B }),
            material: if oled || !windows_transparency() { Material::Solid } else { c.material },
            opacity: c.opacity,
            sm: None,
            k: 0.0,
            shut: 0.0, still: !crate::win::animations_on(),
        }
    }
    /// The radius of a corner: the usual one, or the one the smooth look uses there.
    pub fn rad(&self, usual: f32, smooth: f32) -> f32 {
        self.sm.map_or(usual, |x| self.between(usual, smooth * x.round))
    }
    /// A measure that differs between the two looks.
    pub fn between(&self, usual: f32, smooth: f32) -> f32 {
        usual + (smooth - usual) * self.k
    }
    /// A colour only the smooth look has a name for.
    pub fn pick(&self, usual: Rgba, smooth: impl Fn(&Smooth) -> Rgba) -> Rgba {
        self.sm.as_ref().map_or(usual, |x| usual.fuse(smooth(x), self.k))
    }
    /// What a button or a closed list lies on, and the line around it.
    pub fn button(&self) -> (Rgba, Rgba) {
        (self.pick(self.raised, |x| x.track), self.pick(self.edge, |x| x.track.alpha(0.0)))
    }
    /// The background of a whole window.
    pub fn cover(&self, s: &crate::gfx::Surface, a: crate::gfx::R) {
        let usual = if self.material == Material::Solid { self.bg } else { self.bg.alpha(self.opacity) };
        let Some(x) = &self.sm else { return s.fill(a, 0.0, usual) };
        if self.k < 1.0 {
            s.fill(a, 0.0, usual.alpha(self.shut.max(usual.3 * (1.0 - self.k))));
        }
        if self.material == Material::Solid {
            s.fill(a, 0.0, x.solid.fade(self.k));
        }
        s.pour(a, 0.0, x.tint.0.fade(self.k), x.tint.1.fade(self.k));
    }
    /// Window background: see-through enough for the blur, or fully solid.
    pub fn backdrop(&self, base: Rgba) -> Rgba {
        let usual = if self.material == Material::Solid { base } else { base.alpha(self.opacity) };
        // The glass is there already; bars on it only get a hint of their own.
        self.pick(usual, |_| self.text.alpha(0.025))
    }
    fn blend(&self, to: &Theme, e: f32) -> Theme {
        let c = |a: Rgba, b: Rgba| a.fuse(b, e);
        let l = |a: f32, b: f32| a + (b - a) * e;
        // From dark to light everything passes the same grey. Words cross it quickly, so they stay readable.
        let w = if self.dark == to.dark { e } else { ((e - 0.42) / 0.16).clamp(0.0, 1.0) };
        let word = |a: Rgba, b: Rgba| a.fuse(b, w);
        Theme {
            bg: c(self.bg, to.bg),
            side: c(self.side, to.side),
            panel: c(self.panel, to.panel),
            raised: c(self.raised, to.raised),
            hover: c(self.hover, to.hover),
            press: c(self.press, to.press),
            line: c(self.line, to.line),
            edge: c(self.edge, to.edge),
            text: word(self.text, to.text),
            text2: word(self.text2, to.text2),
            accent: c(self.accent, to.accent),
            accent_text: c(self.accent_text, to.accent_text),
            on_accent: c(self.on_accent, to.on_accent),
            danger: c(self.danger, to.danger),
            good: c(self.good, to.good),
            opacity: l(self.opacity, to.opacity),
            k: l(self.k, to.k),
            shut: if self.k == to.k { 0.0 } else { (1.6 * (std::f32::consts::PI * e).sin()).clamp(0.0, 1.0) },
            sm: to.sm.or(self.sm),
            ..if e < 0.5 { *self } else { *to }
        }
    }
}

/// One look turning into the other, element by element.
pub struct Morph {
    from: Theme,
    to: Theme,
    t: f32,
    last: Instant,
    /// Only colours change, not the look itself.
    quick: bool,
    /// Windows' own part of the look has been swapped.
    dressed: bool,
}
impl Morph {
    /// Go from what is on screen (`now`) to `to`.
    pub fn start(now: &Theme, old: Option<Morph>, to: Theme) -> Option<Morph> {
        if let Some(m) = old {
            if !m.quick && m.to.sm.is_some() == to.sm.is_some() {
                // Same way as before, only the colours were still on their way.
                return Some(Morph { to, ..m });
            }
        } else if *now == to {
            return None;
        }
        (!to.still).then(|| Morph { from: *now, to, t: 0.0, last: Instant::now(), quick: now.k == to.k, dressed: false })
    }
    /// The look right now, and whether the window should be dressed for the new one.
    pub fn step(&mut self) -> (Theme, bool) {
        let dt = std::mem::replace(&mut self.last, Instant::now()).elapsed().as_secs_f32().min(0.034);
        self.t += dt * self.to.sm.or(self.from.sm).map_or(1.0, |x| x.speed) / if self.quick { 0.24 } else { motion::MORPH };
        // Colours start at once, so that they keep up with a slider.
        let e = if self.quick { 1.0 - (1.0 - self.t.min(1.0)).powi(3) } else { motion::bezier((0.45, 0.0), (0.15, 1.0), self.t) };
        let dress = e >= 0.5 && !std::mem::replace(&mut self.dressed, e >= 0.5);
        (if self.done() { self.to } else { self.from.blend(&self.to, e) }, dress)
    }
    pub fn done(&self) -> bool {
        self.t >= 1.0
    }
    pub fn goal(&self) -> &Theme {
        &self.to
    }
}
/// For windows with a title bar: take the next step of a change, if there is one. True while it goes on.
pub fn change(now: &mut Theme, morph: &mut Option<Morph>, h: windows::Win32::Foundation::HWND) -> bool {
    let Some(m) = morph else { return false };
    let (t, dress) = m.step();
    *now = t;
    if dress {
        crate::win::dress(h, m.goal(), crate::config::get().corners, false);
    }
    if m.done() {
        *morph = None;
    }
    morph.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Choice;
    #[test]
    fn every_theme_and_accent_stays_readable() {
        for (id, name) in ThemeId::ITEMS {
            for hex in ACCENTS.iter().map(|a| a.0).chain([0x000000, 0xFFFFFF, 0xFFFF00, 0x0000FF]) {
                let c = Config { theme: *id, accent_mode: AccentMode::Custom, accent: hex, ..Default::default() };
                let t = Theme::resolve(&c, None);
                assert!(t.text.contrast(t.bg) >= 7.0, "{name} text");
                assert!(t.text2.contrast(t.bg) >= 4.5, "{name} secondary text");
                assert!(t.accent.contrast(t.bg) >= 2.9, "{name} accent {hex:06X}");
                assert!(t.on_accent.contrast(t.accent) >= 4.5, "{name} on accent {hex:06X}");
                assert!(t.danger.contrast(t.bg) >= 4.5 && t.good.contrast(t.bg) >= 4.5, "{name} status");
            }
        }
    }
    #[test]
    fn one_look_turns_into_the_other_without_a_jump() {
        // Windows may have animations turned off, as on a build server. This test is about when they're on.
        let usual = Theme { still: false, ..Theme::resolve(&Config { theme: ThemeId::Dark, ..Default::default() }, None) };
        let c = Config { smooth: true, sm_follow: false, sm_anim: crate::config::SmAnim::On, ..Default::default() };
        let smooth = Theme::resolve(&c, None);
        for (a, b) in [(usual, smooth), (smooth, usual)] {
            let mut m = Morph::start(&a, None, b).unwrap();
            let (mut last, mut dressed) = (a, 0);
            while !m.done() {
                m.last = Instant::now() - std::time::Duration::from_millis(10);
                let (t, d) = m.step();
                dressed += d as u32;
                assert!((t.k - last.k).abs() < 0.12 && (t.bg.0 - last.bg.0).abs() < 0.05);
                assert!(!d || t.shut == 1.0);
                // Sizes and colours follow along.
                let rad = t.rad(5.0, 15.0);
                assert!((rad - (5.0 + 10.0 * t.k * t.sm.map_or(1.0, |x| x.round))).abs() < 1e-3);
                last = t;
            }
            assert!(last == b && dressed == 1);
        }
        // Turned back halfway: it goes on from there.
        let mut m = Morph::start(&usual, None, smooth).unwrap();
        m.t = 0.5;
        let half = m.step().0;
        let back = Morph::start(&half, Some(m), usual).unwrap().step().0;
        assert!((back.k - half.k).abs() < 0.05 && back.sm.is_some());
        assert!(Morph::start(&usual, None, usual).is_none());
        let still = Theme::resolve(&Config { sm_anim: crate::config::SmAnim::Off, ..c }, None);
        assert!(Morph::start(&usual, None, still).is_none());
    }
}
