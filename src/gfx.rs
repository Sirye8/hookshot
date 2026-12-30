//! Direct2D drawing on DirectComposition surfaces. Uses the CPU rasteriser (WARP) on purpose:
//! windows are small, and it keeps the graphics driver out of the process and a laptop GPU asleep.
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
};
use windows::Win32::{
    Foundation::*,
    Graphics::{
        Direct2D::{Common::*, *},
        Direct3D::*,
        Direct3D11::*,
        DirectComposition::*,
        DirectWrite::*,
        Dxgi::{Common::*, *},
        Imaging::*,
    },
    System::Com::*,
};
use windows::core::*;
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rgba(pub f32, pub f32, pub f32, pub f32);

impl Rgba {
    pub fn hex(v: u32) -> Self {
        Rgba(((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0, 1.0)
    }
    pub fn to_hex(self) -> u32 {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        (b(self.0) << 16) | (b(self.1) << 8) | b(self.2)
    }
    pub fn alpha(self, a: f32) -> Self {
        Rgba(self.0, self.1, self.2, a)
    }
    pub fn fade(self, k: f32) -> Self {
        Rgba(self.0, self.1, self.2, self.3 * k)
    }
    pub fn mix(self, o: Rgba, t: f32) -> Self {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Rgba(l(self.0, o.0), l(self.1, o.1), l(self.2, o.2), l(self.3, o.3))
    }
    /// Like `mix`, for colours that let different amounts through: weighed by how much there is of each, so
    /// that nothing in between is brighter than both ends.
    pub fn fuse(self, o: Rgba, t: f32) -> Self {
        let a = self.3 + (o.3 - self.3) * t;
        if a <= 0.0 {
            return self.mix(o, t);
        }
        let l = |x: f32, y: f32| (x * self.3 * (1.0 - t) + y * o.3 * t) / a;
        Rgba(l(self.0, o.0), l(self.1, o.1), l(self.2, o.2), a)
    }
    pub fn luma(self) -> f32 {
        let f = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(self.0) + 0.7152 * f(self.1) + 0.0722 * f(self.2)
    }
    /// WCAG contrast ratio.
    pub fn contrast(self, o: Rgba) -> f32 {
        let (a, b) = (self.luma(), o.luma());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    /// Move towards `to` until this colour is readable on `bg`.
    pub fn until_contrast(self, bg: Rgba, to: Rgba, min: f32) -> Rgba {
        (0..=20).map(|i| self.mix(to, i as f32 / 20.0)).find(|c| c.contrast(bg) >= min).unwrap_or(to)
    }
    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
pub const fn r(x: f32, y: f32, w: f32, h: f32) -> R {
    R { x, y, w, h }
}
impl R {
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn has(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn inset(self, d: f32) -> R {
        r(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
    pub fn mid(self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
    /// Largest rectangle of this aspect ratio that fits inside, centred, never enlarged past `w`×`h`.
    pub fn fit(self, w: f32, h: f32) -> R {
        let k = (self.w / w).min(self.h / h).min(1.0);
        let (w, h) = (w * k, h * k);
        r(self.x + (self.w - w) / 2.0, self.y + (self.h - h) / 2.0, w, h)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Text style.
#[derive(Clone, Copy, PartialEq)]
pub struct Ts {
    pub size: f32,
    pub weight: i32,
    pub align: Align,
    pub wrap: bool,
    pub icon: bool,
    pub top: bool,
}
pub const fn ts(size: f32, weight: i32) -> Ts {
    Ts { size, weight, align: Align::Left, wrap: false, icon: false, top: false }
}
impl Ts {
    pub const fn center(mut self) -> Ts {
        self.align = Align::Center;
        self
    }
    pub const fn right(mut self) -> Ts {
        self.align = Align::Right;
        self
    }
    pub const fn wrap(mut self) -> Ts {
        self.wrap = true;
        self.top = true;
        self
    }
}
pub const CAPTION: Ts = ts(12.0, 400);
pub const BODY: Ts = ts(14.0, 400);
pub const STRONG: Ts = ts(14.0, 600);
pub const TITLE: Ts = ts(24.0, 600);

pub struct Gfx {
    dxgi: IDXGIDevice,
    d2d: ID2D1Device,
    dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
    fonts: RefCell<HashMap<(u32, i32, bool), IDWriteTextFormat>>,
    ui_font: PCWSTR,
    /// A typeface the user picked instead.
    own_font: RefCell<HSTRING>,
    icon_font: PCWSTR,
}

thread_local!(static GFX: RefCell<Weak<Gfx>> = const { RefCell::new(Weak::new()) });

thread_local!(static FONT: RefCell<HSTRING> = const { RefCell::new(HSTRING::new()) });
/// Use this typeface from now on. Empty for the one Windows uses.
pub fn use_font(name: &str) {
    FONT.with_borrow_mut(|f| {
        if *f != name {
            *f = name.into();
            if let Some(g) = GFX.with(|g| g.borrow().upgrade()) {
                *g.own_font.borrow_mut() = f.clone();
                g.fonts.borrow_mut().clear();
            }
        }
    });
}
/// Every typeface on this PC, by name.
pub fn fonts() -> Vec<String> {
    let go = || -> Result<Vec<String>> {
        unsafe {
            let (g, mut coll) = (Gfx::get()?, None);
            g.dwrite.GetSystemFontCollection(&mut coll, false)?;
            let coll = coll.ok_or(E_FAIL)?;
            let mut all: Vec<String> = (0..coll.GetFontFamilyCount())
                .filter_map(|n| {
                    let names = coll.GetFontFamily(n).ok()?.GetFamilyNames().ok()?;
                    let (mut at, mut ok) = (0, BOOL(0));
                    let _ = names.FindLocaleName(w!("en-us"), &mut at, &mut ok);
                    let mut b = vec![0u16; names.GetStringLength(at).ok()? as usize + 1];
                    names.GetString(at, &mut b).ok()?;
                    b.pop();
                    Some(String::from_utf16_lossy(&b))
                })
                .collect();
            all.sort_by_key(|n| n.to_lowercase());
            Ok(all)
        }
    };
    go().unwrap_or_default()
}

pub fn wic() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

impl Gfx {
    /// Shared while any window is open; everything is freed when the last one closes.
    pub fn get() -> Result<Rc<Gfx>> {
        if let Some(g) = GFX.with(|g| g.borrow().upgrade()) {
            return Ok(g);
        }
        unsafe {
            let mut dev = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                None,
            )?;
            let dxgi: IDXGIDevice = dev.ok_or(E_FAIL)?.cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&dxgi)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut coll = None;
            dwrite.GetSystemFontCollection(&mut coll, false)?;
            let coll = coll.ok_or(E_FAIL)?;
            let pick = |a: PCWSTR, b: PCWSTR| {
                let (mut i, mut ok) = (0, BOOL(0));
                if coll.FindFamilyName(a, &mut i, &mut ok).is_ok() && ok.as_bool() { a } else { b }
            };
            let g = Rc::new(Gfx {
                ui_font: pick(w!("Segoe UI Variable Text"), w!("Segoe UI")),
                icon_font: pick(w!("Segoe Fluent Icons"), w!("Segoe MDL2 Assets")),
                own_font: FONT.with_borrow(|f| RefCell::new(f.clone())),
                dxgi,
                d2d,
                dwrite,
                wic: wic()?,
                fonts: Default::default(),
            });
            GFX.with(|w| *w.borrow_mut() = Rc::downgrade(&g));
            Ok(g)
        }
    }
    fn format(&self, s: Ts) -> Result<IDWriteTextFormat> {
        let key = ((s.size * 100.0) as u32, s.weight, s.icon);
        if let Some(f) = self.fonts.borrow().get(&key) {
            return Ok(f.clone());
        }
        let own = self.own_font.borrow();
        let f = unsafe {
            self.dwrite.CreateTextFormat(
                if s.icon { self.icon_font } else if own.is_empty() { self.ui_font } else { PCWSTR(own.as_ptr()) },
                None,
                DWRITE_FONT_WEIGHT(s.weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                s.size,
                w!("en-us"),
            )?
        };
        self.fonts.borrow_mut().insert(key, f.clone());
        Ok(f)
    }
    pub fn layout(&self, text: &str, s: Ts, w: f32, h: f32) -> Result<IDWriteTextLayout> {
        unsafe {
            let f = self.format(s)?;
            let t: Vec<u16> = text.encode_utf16().collect();
            let l = self.dwrite.CreateTextLayout(&t, &f, w.max(0.0), h.max(0.0))?;
            l.SetWordWrapping(if s.wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP })?;
            l.SetTextAlignment(match s.align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            l.SetParagraphAlignment(if s.top {
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR
            } else {
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER
            })?;
            if !s.wrap && !s.icon {
                let sign = self.dwrite.CreateEllipsisTrimmingSign(&f)?;
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                l.SetTrimming(&trim, &sign)?;
            }
            Ok(l)
        }
    }
}

/// A decoded picture. Pixels are premultiplied BGRA.
#[derive(Clone)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

/// Decode any image Windows understands, shrinking it to fit `max` on the longer side.
/// Also returns the original size.
pub fn decode(bytes: &[u8], max: u32) -> Result<(Pixels, (u32, u32))> {
    unsafe {
        let wic = wic()?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let dec = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || w as u64 * h as u64 > 120_000_000 {
            return Err(E_INVALIDARG.into());
        }
        let k = (max as f64 / w.max(h) as f64).min(1.0);
        let (nw, nh) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, nw, nh, WICBitmapInterpolationModeFant)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut data = vec![0u8; nw as usize * nh as usize * 4];
        conv.CopyPixels(std::ptr::null(), nw * 4, &mut data)?;
        Ok((Pixels { w: nw, h: nh, data }, (w, h)))
    }
}

/// Encode as PNG. Nothing but pixels is written, so metadata from the source is gone.
pub fn encode_png(p: &Pixels) -> Result<Vec<u8>> {
    encode(p, None)
}
/// JPEG has no transparency, so see-through parts turn white.
pub fn encode_jpeg(p: &Pixels, quality: f32) -> Result<Vec<u8>> {
    let mut p = p.clone();
    for c in p.data.chunks_exact_mut(4) {
        let rest = 255 - c[3];
        c[..3].iter_mut().for_each(|v| *v = v.saturating_add(rest));
        c[3] = 255;
    }
    encode(&p, Some(quality))
}
fn encode(p: &Pixels, jpeg: Option<f32>) -> Result<Vec<u8>> {
    unsafe {
        let wic = wic()?;
        let mem = StructuredStorage::CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let kind = if jpeg.is_some() { &GUID_ContainerFormatJpeg } else { &GUID_ContainerFormatPng };
        let enc = wic.CreateEncoder(kind, std::ptr::null())?;
        enc.Initialize(&mem, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        enc.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or(E_FAIL)?;
        if let (Some(q), Some(o)) = (jpeg, &options) {
            let mut name: Vec<u16> = "ImageQuality\0".encode_utf16().collect();
            let bag = StructuredStorage::PROPBAG2 { pstrName: PWSTR(name.as_mut_ptr()), ..Default::default() };
            o.Write(1, &bag, &q.into())?;
        }
        frame.Initialize(options.as_ref())?;
        if jpeg.is_some() {
            frame.SetSize(p.w, p.h)?;
            let mut format = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut format)?;
        }
        let src = wic.CreateBitmapFromMemory(p.w, p.h, &GUID_WICPixelFormat32bppPBGRA, p.w * 4, &p.data)?;
        frame.WriteSource(&src, std::ptr::null())?;
        frame.Commit()?;
        enc.Commit()?;
        let mut stat = STATSTG::default();
        mem.Stat(&mut stat, STATFLAG_NONAME)?;
        mem.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![0u8; stat.cbSize as usize];
        let mut got = 0;
        mem.Read(out.as_mut_ptr() as _, out.len() as u32, Some(&mut got)).ok()?;
        out.truncate(got as usize);
        Ok(out)
    }
}

impl Pixels {
    pub fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.w + x) * 4) as usize;
        self.data[i..i + 4].try_into().unwrap()
    }
    /// Build a picture by asking where each pixel comes from.
    fn from(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Pixels {
        let data = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| f(x, y)).collect();
        Pixels { w, h, data }
    }
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Pixels {
        Self::from(w, h, |a, b| self.at(x + a, y + b))
    }
    /// A quarter turn clockwise.
    pub fn turned(&self) -> Pixels {
        Self::from(self.h, self.w, |x, y| self.at(y, self.h - 1 - x))
    }
    pub fn flipped(&self, across: bool) -> Pixels {
        Self::from(self.w, self.h, |x, y| if across { self.at(self.w - 1 - x, y) } else { self.at(x, self.h - 1 - y) })
    }
    /// Average a region into cells of about `cell` pixels. The detail inside a cell is really gone.
    pub fn cells(&self, a: R, cell: f32) -> Pixels {
        let x0 = a.x.max(0.0) as u32;
        let y0 = a.y.max(0.0) as u32;
        let (x1, y1) = ((a.right().ceil() as u32).min(self.w), (a.bottom().ceil() as u32).min(self.h));
        let (w, h) = (x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1));
        let n = |v: u32| ((v as f32 / cell.max(2.0)).round() as u32).max(1);
        let (cw, ch) = (n(w), n(h));
        Self::from(cw, ch, |cx, cy| {
            let (ax, bx) = (x0 + cx * w / cw, (x0 + (cx + 1) * w / cw).min(self.w));
            let (ay, by) = (y0 + cy * h / ch, (y0 + (cy + 1) * h / ch).min(self.h));
            let mut sum = [0u32; 4];
            for y in ay..by {
                for x in ax..bx {
                    self.at(x, y).iter().zip(&mut sum).for_each(|(v, s)| *s += *v as u32);
                }
            }
            let count = (bx.saturating_sub(ax) * by.saturating_sub(ay)).max(1);
            sum.map(|s| (s / count) as u8)
        })
    }
    /// The most present saturated colour, used for the "match the snip" accent.
    pub fn accent(&self) -> Option<Rgba> {
        let mut bins = [(0f32, 0f32, 0f32, 0f32); 24];
        for px in self.data.chunks_exact(4).step_by(3) {
            let (b, g, r) = (px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0);
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            let c = max - min;
            if c < 0.18 {
                continue;
            }
            let hue = if max == r {
                ((g - b) / c).rem_euclid(6.0)
            } else if max == g {
                (b - r) / c + 2.0
            } else {
                (r - g) / c + 4.0
            };
            let bin = &mut bins[(hue * 4.0) as usize % 24];
            *bin = (bin.0 + r * c, bin.1 + g * c, bin.2 + b * c, bin.3 + c);
        }
        let best = bins.iter().max_by(|a, b| a.3.total_cmp(&b.3))?;
        let enough = self.data.len() as f32 / 12.0 * 0.01;
        (best.3 > enough).then(|| Rgba(best.0 / best.3, best.1 / best.3, best.2 / best.3, 1.0))
    }
}

/// How a surface gets onto its window.
enum Show {
    Plain(IDCompositionDevice, #[allow(dead_code)] IDCompositionTarget, IDCompositionVisual),
    Glass(crate::glass::Glass),
}

pub struct Surface {
    pub gfx: Rc<Gfx>,
    swap: IDXGISwapChain1,
    dc: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    show: Show,
    /// The blurred wallpaper, once it's needed, and where it goes.
    wall: RefCell<Option<ID2D1Bitmap1>>,
    pub px: (u32, u32),
    pub scale: f32,
}

impl Surface {
    pub fn new(hwnd: HWND, w: u32, h: u32, scale: f32) -> Result<Surface> {
        Self::make(hwnd, w, h, scale, None)
    }
    /// For a borderless window in the smooth look. Falls back to a plain one where glass isn't possible.
    pub fn glass(hwnd: HWND, w: u32, h: u32, scale: f32, t: &crate::theme::Theme) -> Result<Surface> {
        let live = t.sm.is_some_and(|x| x.glass == crate::config::SmGlass::Live);
        let how = live.then_some(if t.dark { 1.55 } else { 1.35 });
        if t.sm.is_some() {
            match Self::make(hwnd, w, h, scale, Some(how)) {
                Err(e) => crate::log(&format!("no glass on this PC: {e}")),
                ok => return ok,
            }
        }
        Self::make(hwnd, w, h, scale, None)
    }
    /// For a picture that floats over the screen on its own.
    pub fn floating(hwnd: HWND, w: u32, h: u32) -> Result<Surface> {
        Self::make(hwnd, w, h, 1.0, Some(None))
    }
    pub fn turn(&self, scale: f32, opacity: f32, degrees: f32) {
        if let Show::Glass(g) = &self.show {
            let _ = g.turn(self.px, 0.0, scale, opacity, degrees);
        }
    }
    fn make(hwnd: HWND, w: u32, h: u32, scale: f32, glass: Option<Option<f32>>) -> Result<Surface> {
        unsafe {
            let gfx = Gfx::get()?;
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let px = (w.max(1), h.max(1));
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: px.0,
                Height: px.1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&gfx.dxgi, &desc, None)?;
            let show = if let Some(live) = glass {
                Show::Glass(crate::glass::Glass::new(hwnd, &swap, live)?)
            } else {
                let dcomp: IDCompositionDevice = DCompositionCreateDevice(&gfx.dxgi)?;
                let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
                let visual = dcomp.CreateVisual()?;
                visual.SetContent(&swap)?;
                target.SetRoot(&visual)?;
                dcomp.Commit()?;
                Show::Plain(dcomp, target, visual)
            };
            let dc = gfx.d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = dc.CreateSolidColorBrush(&Rgba::default().d2d(), None)?;
            let s = Surface { gfx, swap, dc, brush, show, wall: Default::default(), px, scale };
            s.bind()?;
            Ok(s)
        }
    }
    fn bind(&self) -> Result<()> {
        unsafe {
            let buf: IDXGISurface = self.swap.GetBuffer(0)?;
            let dpi = 96.0 * self.scale;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let bmp = self.dc.CreateBitmapFromDxgiSurface(&buf, Some(&props))?;
            self.dc.SetTarget(&bmp);
            self.dc.SetDpi(dpi, dpi);
            Ok(())
        }
    }
    pub fn resize(&mut self, w: u32, h: u32, scale: f32) -> Result<()> {
        let px = (w.max(1), h.max(1));
        if px == self.px && scale == self.scale {
            return Ok(());
        }
        (self.px, self.scale) = (px, scale);
        unsafe {
            self.dc.SetTarget(None);
            self.swap.ResizeBuffers(0, px.0, px.1, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.bind()
    }
    pub fn size(&self) -> (f32, f32) {
        (self.px.0 as f32 / self.scale, self.px.1 as f32 / self.scale)
    }
    pub fn begin(&self) {
        unsafe {
            self.dc.BeginDraw();
            self.dc.Clear(Some(&Rgba::default().d2d()));
        }
    }
    pub fn end(&self) -> Result<()> {
        unsafe {
            self.dc.EndDraw(None, None)?;
            self.swap.Present(1, DXGI_PRESENT(0)).ok()?;
            if let Show::Plain(d, ..) = &self.show { d.Commit() } else { Ok(()) }
        }
    }
    pub fn is_glass(&self) -> bool {
        matches!(self.show, Show::Glass(_))
    }
    /// Round the glass, and shrink or fade it as a whole. `rad` in drawing units.
    pub fn form(&self, rad: f32, scale: f32, opacity: f32) {
        if let Show::Glass(g) = &self.show {
            let _ = g.set(self.px, rad * self.scale, scale, opacity);
        }
    }
    /// Squeeze or stretch everything into `inner` pixels, for a window of `to` that isn't as large as what is drawn.
    pub fn pull(&self, to: (f32, f32), inner: (f32, f32), rad: f32, opacity: f32) {
        let _ = match &self.show {
            Show::Glass(g) => g.pull(self.px, to, inner, rad, opacity),
            Show::Plain(_, _, v) => unsafe {
                v.SetTransform2(&Matrix3x2 { m11: inner.0 / self.px.0 as f32, m12: 0.0, m21: 0.0, m22: inner.1 / self.px.1 as f32, m31: 0.0, m32: 0.0 })
            },
        };
    }
    fn falling(&self, a: R, top: Rgba, bottom: Rgba) -> Result<ID2D1LinearGradientBrush> {
        unsafe {
            let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: top.d2d() }, D2D1_GRADIENT_STOP { position: 1.0, color: bottom.d2d() }];
            let stops = self.dc.cast::<ID2D1RenderTarget>()?.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { x: 0.0, y: a.y }, endPoint: Vector2 { x: 0.0, y: a.bottom() } };
            self.dc.CreateLinearGradientBrush(&line, None, &stops)
        }
    }
    /// Fill with a colour that turns into another one towards the bottom.
    pub fn pour(&self, a: R, rad: f32, top: Rgba, bottom: Rgba) {
        if let Ok(b) = self.falling(a, top, bottom) {
            let rr = D2D1_ROUNDED_RECT { rect: a.d2d(), radiusX: rad, radiusY: rad };
            unsafe { self.dc.FillRoundedRectangle(&rr, &b) }
        }
    }
    /// Like `stroke`, from one colour to another.
    pub fn edge(&self, a: R, rad: f32, top: Rgba, bottom: Rgba, w: f32) {
        if let Ok(b) = self.falling(a, top, bottom) {
            let rad = (rad - w / 2.0).max(0.0);
            let rr = D2D1_ROUNDED_RECT { rect: a.inset(w / 2.0).d2d(), radiusX: rad, radiusY: rad };
            unsafe { self.dc.DrawRoundedRectangle(&rr, &b, w, None) }
        }
    }
    /// Light that spreads inside a control from where it was pressed. `k` goes from 0 to 1.
    pub fn bloom(&self, a: R, rad: f32, (x, y): (f32, f32), k: f32, c: Rgba) {
        let go = || -> Result<()> {
            unsafe {
                let fade = if k < 0.15 { 0.7 + 2.0 * k } else if k < 0.4 { 1.0 - (k - 0.15) } else { 0.75 * (1.0 - k) / 0.6 };
                let at = |position: f32, a: f32| D2D1_GRADIENT_STOP { position, color: c.fade(a * fade).d2d() };
                let stops = [at(0.0, 1.0), at(0.35, 0.62), at(0.7, 0.18), at(1.0, 0.0)];
                let stops = self.dc.cast::<ID2D1RenderTarget>()?.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                let far = (x - a.x).max(a.right() - x).hypot((y - a.y).max(a.bottom() - y)) * 1.35;
                let size = far * (0.12 + 0.88 * (1.0 - (1.0 - k).powi(4)));
                let p = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: Vector2 { x, y }, radiusX: size, radiusY: size, ..Default::default() };
                let b = self.dc.CreateRadialGradientBrush(&p, None, &stops)?;
                let rr = D2D1_ROUNDED_RECT { rect: a.d2d(), radiusX: rad, radiusY: rad };
                self.dc.FillRoundedRectangle(&rr, &b);
                Ok(())
            }
        };
        let _ = go();
    }
    /// A picture stretched over `to`, seen through the rounded shape `a`.
    pub fn photo(&self, b: &ID2D1Bitmap1, to: R, a: R, rad: f32) {
        unsafe {
            let size = b.GetSize();
            let place = Matrix3x2 { m11: to.w / size.width, m12: 0.0, m21: 0.0, m22: to.h / size.height, m31: to.x, m32: to.y };
            let how = D2D1_BITMAP_BRUSH_PROPERTIES1 { interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, ..Default::default() };
            let look = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: place };
            if let Ok(brush) = self.dc.CreateBitmapBrush(b, Some(&how), Some(&look)) {
                let rr = D2D1_ROUNDED_RECT { rect: a.d2d(), radiusX: rad, radiusY: rad };
                self.dc.FillRoundedRectangle(&rr, &brush);
            }
        }
    }
    /// The wallpaper as glass. `get` tells where the screen is, seen from this window, and
    /// brings the picture when asked to.
    pub fn wallpaper(&self, a: R, rad: f32, get: impl FnOnce(bool) -> Option<(Option<Pixels>, R)>) -> bool {
        let mut wall = self.wall.borrow_mut();
        let Some((p, at)) = get(wall.is_none()) else { return false };
        if let Some(p) = p {
            *wall = self.bitmap(&p).ok();
        }
        let Some(b) = &*wall else { return false };
        self.photo(b, at, a, rad);
        true
    }

    fn paint(&self, c: Rgba) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c.d2d()) };
        &self.brush
    }
    pub fn fill(&self, a: R, rad: f32, c: Rgba) {
        unsafe {
            if rad <= 0.0 {
                self.dc.FillRectangle(&a.d2d(), self.paint(c));
            } else {
                let rr = D2D1_ROUNDED_RECT { rect: a.d2d(), radiusX: rad, radiusY: rad };
                self.dc.FillRoundedRectangle(&rr, self.paint(c));
            }
        }
    }
    /// Outline drawn fully inside the rectangle.
    pub fn stroke(&self, a: R, rad: f32, c: Rgba, w: f32) {
        let rad = (rad - w / 2.0).max(0.0);
        let rr = D2D1_ROUNDED_RECT { rect: a.inset(w / 2.0).d2d(), radiusX: rad, radiusY: rad };
        unsafe { self.dc.DrawRoundedRectangle(&rr, self.paint(c), w, None) }
    }
    pub fn circle(&self, x: f32, y: f32, rad: f32, c: Rgba) {
        let e = D2D1_ELLIPSE { point: Vector2 { x, y }, radiusX: rad, radiusY: rad };
        unsafe { self.dc.FillEllipse(&e, self.paint(c)) }
    }
    pub fn text(&self, t: &str, a: R, s: Ts, c: Rgba) {
        if let Ok(l) = self.gfx.layout(t, s, a.w, a.h) {
            unsafe {
                self.dc.DrawTextLayout(Vector2 { x: a.x, y: a.y }, &l, self.paint(c), D2D1_DRAW_TEXT_OPTIONS_NONE)
            }
        }
    }
    pub fn icon(&self, glyph: char, a: R, size: f32, c: Rgba) {
        let s = Ts { icon: true, ..ts(size, 400).center() };
        self.text(glyph.encode_utf8(&mut [0; 4]), a, s, c);
    }
    /// Width and height the text needs when laid out in `w`.
    pub fn measure(&self, t: &str, s: Ts, w: f32) -> (f32, f32) {
        let mut m = DWRITE_TEXT_METRICS::default();
        if let Ok(l) = self.gfx.layout(t, Ts { align: Align::Left, ..s }, w, 10_000.0) {
            unsafe {
                let _ = l.GetMetrics(&mut m);
            }
        }
        (m.widthIncludingTrailingWhitespace.ceil(), m.height.ceil())
    }
    pub fn bitmap(&self, p: &Pixels) -> Result<ID2D1Bitmap1> {
        unsafe {
            let b = self.gfx.wic.CreateBitmapFromMemory(p.w, p.h, &GUID_WICPixelFormat32bppPBGRA, p.w * 4, &p.data)?;
            self.dc.CreateBitmapFromWicBitmap(&b, None)
        }
    }
    pub fn image(&self, b: &ID2D1Bitmap1, a: R, opacity: f32) {
        let mode = D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;
        unsafe { self.dc.DrawBitmap(b, Some(&a.d2d()), opacity, mode, None, None) }
    }
    pub fn clip(&self, a: R) {
        unsafe { self.dc.PushAxisAlignedClip(&a.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) }
    }
    pub fn unclip(&self) {
        unsafe { self.dc.PopAxisAlignedClip() }
    }

    /// Everything drawn next is stretched around the middle of `a` and moved down by `dy`.
    pub fn posed(&self, a: R, (kx, ky): (f32, f32), dy: f32) {
        let (x, y) = a.mid();
        unsafe { self.dc.SetTransform(&Matrix3x2 { m11: kx, m12: 0.0, m21: 0.0, m22: ky, m31: x - x * kx, m32: y - y * ky + dy }) }
    }
    /// Until `unveil`, everything goes into `a` as one see-through sheet.
    pub fn veil(&self, a: R, opacity: f32) {
        self.layer(a, opacity, None);
    }
    /// Until `unveil`, what is drawn into `a` gets softer towards its edges, over so many units.
    pub fn soft(&self, a: R, opacity: f32, across: bool, (start, end): (f32, f32)) {
        let long = if across { a.w } else { a.h }.max(1.0);
        let (p, q) = ((start / long).min(0.5), (end / long).min(0.5));
        let at = |position: f32, a: f32| D2D1_GRADIENT_STOP { position, color: Rgba(0.0, 0.0, 0.0, a).d2d() };
        let stops = [at(0.0, (p == 0.0) as u8 as f32), at(p, 1.0), at(1.0 - q, 1.0), at(1.0, (q == 0.0) as u8 as f32)];
        let (x, y) = if across { (a.right(), a.y) } else { (a.x, a.bottom()) };
        let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { x: a.x, y: a.y }, endPoint: Vector2 { x, y } };
        let go = || -> Result<ID2D1Brush> {
            unsafe {
                let stops = self.dc.cast::<ID2D1RenderTarget>()?.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                self.dc.CreateLinearGradientBrush(&line, None, &stops)?.cast()
            }
        };
        self.layer(a, opacity, go().ok());
    }
    fn layer(&self, a: R, opacity: f32, mask: Option<ID2D1Brush>) {
        let mut p = D2D1_LAYER_PARAMETERS1 {
            contentBounds: a.d2d(),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: 0.0, m32: 0.0 },
            opacity: opacity.clamp(0.0, 1.0),
            opacityBrush: std::mem::ManuallyDrop::new(mask),
            ..Default::default()
        };
        unsafe {
            self.dc.PushLayer(&p, None);
            std::mem::ManuallyDrop::drop(&mut p.opacityBrush);
        }
    }
    pub fn unveil(&self) {
        unsafe { self.dc.PopLayer() }
    }

    // ---- pictures: drawing in picture coordinates, and drawing into a picture ----

    /// Everything drawn next is scaled by `k` and moved to `x`, `y`.
    pub fn zoomed(&self, k: f32, x: f32, y: f32) {
        unsafe { self.dc.SetTransform(&Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: x, m32: y }) }
    }
    /// Like `zoomed`, then turned by `degrees` around `mid` and stretched by `kx`, `ky`; -1 is mirrored.
    pub fn spun(&self, k: f32, (x, y): (f32, f32), mid: (f32, f32), degrees: f32, (kx, ky): (f32, f32)) {
        let ((sin, cos), (x, y)) = (degrees.to_radians().sin_cos(), (x - mid.0, y - mid.1));
        let m = Matrix3x2 {
            m11: k * kx * cos,
            m12: k * kx * sin,
            m21: -k * ky * sin,
            m22: k * ky * cos,
            m31: x * kx * cos - y * ky * sin + mid.0,
            m32: x * kx * sin + y * ky * cos + mid.1,
        };
        unsafe { self.dc.SetTransform(&m) }
    }
    pub fn unzoomed(&self) {
        self.zoomed(1.0, 0.0, 0.0);
    }
    /// Same as `image`, but without smoothing: pixels stay square.
    pub fn blocks(&self, b: &ID2D1Bitmap1, a: R) {
        unsafe { self.dc.DrawBitmap(b, Some(&a.d2d()), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None) }
    }
    /// A line through the points. `smooth` rounds the corners, for freehand strokes.
    pub fn path(&self, p: &[(f32, f32)], w: f32, c: Rgba, smooth: bool) {
        let v = |p: (f32, f32)| Vector2 { x: p.0, y: p.1 };
        let go = || -> Result<()> {
            unsafe {
                let f = self.dc.GetFactory()?;
                let g = f.CreatePathGeometry()?;
                let k = g.Open()?;
                k.BeginFigure(v(p[0]), D2D1_FIGURE_BEGIN_HOLLOW);
                if smooth && p.len() > 2 {
                    for q in p[1..].windows(2) {
                        let mid = ((q[0].0 + q[1].0) / 2.0, (q[0].1 + q[1].1) / 2.0);
                        k.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: v(q[0]), point2: v(mid) });
                    }
                    k.AddLine(v(p[p.len() - 1]));
                } else {
                    p[1..].iter().for_each(|q| k.AddLine(v(*q)));
                }
                k.EndFigure(D2D1_FIGURE_END_OPEN);
                k.Close()?;
                let round = D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                };
                let style = f.CreateStrokeStyle(&round, None)?;
                self.dc.DrawGeometry(&g, self.paint(c), w, &style);
                Ok(())
            }
        };
        match p {
            [] => {}
            [(x, y)] => self.circle(*x, *y, w / 2.0, c),
            _ => drop(go()),
        }
    }
    pub fn ellipse(&self, a: R, c: Rgba, w: f32) {
        let (x, y) = a.mid();
        let e = D2D1_ELLIPSE { point: Vector2 { x, y }, radiusX: a.w / 2.0, radiusY: a.h / 2.0 };
        unsafe { self.dc.DrawEllipse(&e, self.paint(c), w, None) }
    }
    pub fn oval(&self, a: R, c: Rgba) {
        let (x, y) = a.mid();
        let e = D2D1_ELLIPSE { point: Vector2 { x, y }, radiusX: a.w / 2.0, radiusY: a.h / 2.0 };
        unsafe { self.dc.FillEllipse(&e, self.paint(c)) }
    }
    pub fn laid(&self, l: &IDWriteTextLayout, x: f32, y: f32, c: Rgba) {
        unsafe { self.dc.DrawTextLayout(Vector2 { x, y }, l, self.paint(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) }
    }
    fn blank(&self, w: u32, h: u32, options: D2D1_BITMAP_OPTIONS) -> Result<ID2D1Bitmap1> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: options,
            ..Default::default()
        };
        unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &props) }
    }
    /// Draw into a new picture instead of the window. Not between `begin` and `end`.
    pub fn picture(&self, w: u32, h: u32, draw: impl FnOnce(&Surface)) -> Result<ID2D1Bitmap1> {
        unsafe {
            let b = self.blank(w, h, D2D1_BITMAP_OPTIONS_TARGET)?;
            let old = self.dc.GetTarget()?;
            self.dc.SetTarget(&b);
            self.dc.SetDpi(96.0, 96.0);
            self.begin();
            draw(self);
            self.unzoomed();
            let done = self.dc.EndDraw(None, None);
            self.dc.SetTarget(&old);
            self.dc.SetDpi(96.0 * self.scale, 96.0 * self.scale);
            done.map(|_| b)
        }
    }
    pub fn read(&self, b: &ID2D1Bitmap1) -> Result<Pixels> {
        unsafe {
            let size = b.GetPixelSize();
            let (w, h) = (size.width, size.height);
            let copy = self.blank(w, h, D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW)?;
            copy.CopyFromBitmap(None, b, None)?;
            let m = copy.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut data = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h as usize {
                data.extend_from_slice(std::slice::from_raw_parts(m.bits.add(y * m.pitch as usize), w as usize * 4));
            }
            copy.Unmap()?;
            Ok(Pixels { w, h, data })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pixels_turn_flip_crop_and_blur() {
        let p = Pixels::from(3, 2, |x, y| [x as u8, y as u8, 0, 255]);
        let t = p.turned();
        assert_eq!(((t.w, t.h), t.at(1, 0), t.at(0, 2)), ((2, 3), [0, 0, 0, 255], [2, 1, 0, 255]));
        assert_eq!(t.turned().turned().turned().data, p.data);
        assert_eq!((p.flipped(true).at(0, 1), p.flipped(false).at(0, 1)), ([2, 1, 0, 255], [0, 0, 0, 255]));
        assert_eq!(p.crop(1, 1, 2, 1).data, [1, 1, 0, 255, 2, 1, 0, 255]);
        let b = Pixels::from(40, 20, |x, _| if x % 2 == 0 { [0, 0, 0, 255] } else { [200, 200, 200, 255] });
        let c = b.cells(r(-5.0, 0.0, 90.0, 20.0), 10.0);
        assert_eq!((c.w, c.h, c.at(0, 0)), (4, 2, [100, 100, 100, 255]));
    }
    #[test]
    fn png_survives_a_round_trip_and_shrinks() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let p = Pixels { w: 40, h: 20, data: [10u8, 20, 200, 255].repeat(800) };
        let png = encode_png(&p).unwrap();
        let (small, full) = decode(&png, 10).unwrap();
        assert_eq!((full, small.w, small.h), ((40, 20), 10, 5));
        assert_eq!(&small.data[..4], &[10, 20, 200, 255]);
        assert!(small.accent().unwrap().0 > 0.7);
        assert!(decode(b"not an image", 10).is_err());
    }
}
