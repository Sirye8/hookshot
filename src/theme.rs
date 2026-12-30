//! Colour tokens for every theme, plus accent handling.
use crate::config::{AccentMode, Config, Material, ThemeId};
use crate::gfx::Rgba;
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
    pub sm: Option<crate::smooth::Smooth>,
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
            return crate::smooth::theme(c);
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
        }
    }
    /// The radius of a corner: the usual one, or the one the smooth look uses there.
    pub fn rad(&self, usual: f32, smooth: f32) -> f32 {
        self.sm.map_or(usual, |x| smooth * x.round)
    }
    /// What a button or a closed list lies on, and the line around it.
    pub fn button(&self) -> (Rgba, Rgba) {
        self.sm.map_or((self.raised, self.edge), |x| (x.track, x.track.alpha(0.0)))
    }
    /// The background of a whole window.
    pub fn cover(&self, s: &crate::gfx::Surface, a: crate::gfx::R) {
        match &self.sm {
            Some(x) if self.material != Material::Solid => s.pour(a, 0.0, x.tint.0, x.tint.1),
            Some(x) => {
                s.fill(a, 0.0, x.solid);
                s.pour(a, 0.0, x.tint.0, x.tint.1);
            }
            None => s.fill(a, 0.0, self.backdrop(self.bg)),
        }
    }
    /// Window background: see-through enough for the blur, or fully solid.
    pub fn backdrop(&self, base: Rgba) -> Rgba {
        if self.sm.is_some() {
            // The glass is there already; bars on it only get a hint of their own.
            return self.text.alpha(0.025);
        }
        if self.material == Material::Solid { base } else { base.alpha(self.opacity) }
    }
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
}
