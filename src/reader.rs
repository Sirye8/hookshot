//! The text preview: the picture with its text ready to select, and a translation in the same spots.
use crate::{
    app::{Ev, Snip, post},
    canvas::{Canvas, held},
    config::{self, Breaks, Choice, Config, Cover, Lang, StartZoom, Wheel},
    gfx::*,
    marks::{grown, readable},
    ocr::{self, Line},
    store::Kind as Keep,
    motion,
    theme::{self, Morph, Theme},
    translate,
    ui::*,
    win,
    win::{Next, View},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Instant,
};
use windows::Win32::{
    Foundation::*,
    Graphics::{
        Direct2D::ID2D1Bitmap1,
        DirectWrite::{DWRITE_HIT_TEST_METRICS, IDWriteTextLayout},
        Gdi::*,
    },
    System::Com::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows::core::w;

/// A picture leaving the preview.
pub struct Shot {
    pub png: Vec<u8>,
    pub app: String,
    pub kind: Keep,
    pub to: To,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum To {
    Clipboard,
    File,
    Upload,
    /// Only Hookshot's folder, if that's turned on.
    Folder,
}

/// One row of text on screen, with the position of every gap between letters.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    chars: Vec<char>,
    xs: Vec<f32>,
    y: f32,
    h: f32,
    block: usize,
    /// Wrapped to fit, so there is no real line break after it.
    soft: bool,
}
/// Row and letter.
type Spot = (usize, usize);

/// A translated paragraph, laid out over the original.
struct Patch {
    back: R,
    paper: Rgba,
    ink: Rgba,
    at: (f32, f32),
    layout: IDWriteTextLayout,
}

enum News {
    Read(Result<ocr::Read, String>),
    Translated(Lang, Result<translate::Done, String>),
}
const WM_NEWS: u32 = WM_APP + 10;

pub struct Reader {
    src: Arc<Snip>,
    px: Pixels,
    surface: Option<Surface>,
    bitmap: Option<ID2D1Bitmap1>,
    theme: Theme,
    morph: Option<Morph>,
    mem: Mem,
    input: Input,
    canvas: Canvas,
    news: Arc<Mutex<Vec<News>>>,
    cancel: Arc<AtomicBool>,
    read: Option<ocr::Read>,
    rows: Vec<Row>,
    patches: Vec<Patch>,
    /// The text that came back, kept to lay it out again after a change.
    texts: Vec<String>,
    other: Vec<Row>,
    from: String,
    to: Lang,
    done_for: Option<Lang>,
    translated: bool,
    working: bool,
    /// Translate as soon as the text is read.
    eager: bool,
    error: Option<String>,
    note: Option<(String, Instant)>,
    /// The last thing said over the picture, for while it fades away.
    said: (String, bool),
    sel: Option<(Spot, Spot)>,
    drag: bool,
    pan: Option<(f32, f32)>,
    clicks: (u32, Instant, (f32, f32)),
    ask: Option<To>,
    over_text: bool,
    started: bool,
    /// How far the translation and the tint have faded in.
    fade: (f32, f32),
}

const BAR: f32 = 48.0;
const FOOT: f32 = 26.0;
const MIN_W: f32 = 760.0;

pub fn open(src: Arc<Snip>, translate: bool) -> windows::core::Result<HWND> {
    let (px, _) = decode(&src.data, 16_000)?;
    let c = config::get();
    let theme = Theme::resolve(&c, None);
    let (info, k) = win::monitor_info(unsafe { MonitorFromPoint(win::cursor(), MONITOR_DEFAULTTONEAREST) });
    let a = info.rcWork;
    let (aw, ah) = ((a.right - a.left) as f32, (a.bottom - a.top) as f32);
    let w = (px.w as f32 + 48.0 * k).clamp(MIN_W * k, (aw * 0.92).max(MIN_W * k)).min(aw) as i32;
    let h = (px.h as f32 + (BAR + FOOT + 80.0) * k).clamp(380.0 * k, (ah * 0.92).max(380.0 * k)).min(ah) as i32;
    let (x, y) = ((a.left + a.right - w) / 2, (a.top + a.bottom - h) / 2);
    let v = Rc::new(RefCell::new(Reader {
        px,
        surface: None,
        bitmap: None,
        theme,
        morph: None,
        mem: Mem::default(),
        input: Input::default(),
        canvas: Canvas::new(c.ed_wheel == Wheel::Zoom),
        news: Arc::default(),
        cancel: Arc::default(),
        read: None,
        rows: vec![],
        patches: vec![],
        texts: vec![],
        other: vec![],
        from: String::new(),
        to: c.translate_to,
        done_for: None,
        translated: false,
        working: true,
        eager: translate || c.translate_auto,
        error: None,
        note: None,
        said: Default::default(),
        sel: None,
        drag: false,
        pan: None,
        clicks: (0, Instant::now(), (0.0, 0.0)),
        ask: None,
        over_text: false,
        started: false,
        fade: (0.0, 0.0),
        src: src.clone(),
    }));
    let at = RECT { left: x, top: y, right: x + w, bottom: y + h };
    let hwnd = win::create(v.clone(), w!("Text in this snip"), WINDOW_EX_STYLE(0), WS_OVERLAPPEDWINDOW, at)?;
    win::dress(hwnd, &theme, c.corners, false);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    let want = c.ocr_lang.clone();
    v.borrow().work(hwnd, move |_| News::Read(ocr::read(&src.data, &want)));
    win::redraw(hwnd);
    Ok(hwnd)
}

/// Spread the letters of a recognised word over its width. Close enough to point at single letters.
fn spread(word: &str, at: R) -> Vec<f32> {
    let weight = |c: char| match c {
        'i' | 'l' | 'j' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.5,
        't' | 'f' | 'r' | '(' | ')' | '-' | '1' => 0.7,
        'm' | 'w' | 'M' | 'W' | '@' => 1.5,
        c if c.is_uppercase() => 1.2,
        _ => 1.0,
    };
    let all: f32 = word.chars().map(weight).sum();
    let mut x = 0.0;
    let ends = word.chars().map(|c| {
        x += weight(c);
        at.x + at.w * x / all
    });
    std::iter::once(at.x).chain(ends).collect()
}
fn rows_of(lines: &[Line]) -> Vec<Row> {
    lines
        .iter()
        .map(|l| {
            let a = l.area();
            let mut row = Row { chars: vec![], xs: vec![a.x], y: a.y, h: a.h, block: l.block, soft: false };
            let mut before = String::new();
            for w in &l.words {
                let xs = spread(&w.text, w.at);
                if ocr::space(&before, &w.text) {
                    row.chars.push(' ');
                    row.xs.push(xs[0]);
                }
                row.chars.extend(w.text.chars());
                row.xs.extend(&xs[1..]);
                before.clone_from(&w.text);
            }
            row
        })
        .collect()
}
/// The text between two spots, with or without the line breaks of the picture.
fn text_of(rows: &[Row], (a, b): (Spot, Spot), breaks: Breaks) -> String {
    let (a, b) = (a.min(b), a.max(b));
    let mut out = String::new();
    let last = b.0.min(rows.len().saturating_sub(1));
    for n in a.0..=last {
        let row = &rows[n];
        let from = if n == a.0 { a.1.min(row.chars.len()) } else { 0 };
        let to = if n == b.0 { b.1.min(row.chars.len()) } else { row.chars.len() };
        out.extend(&row.chars[from..to.max(from)]);
        if n == last {
            break;
        }
        let next = &rows[n + 1];
        if row.soft {
            continue;
        }
        if breaks == Breaks::Join && next.block == row.block {
            let first = next.chars.first().copied().unwrap_or(' ');
            if out.ends_with('-') && first.is_lowercase() {
                out.pop();
            } else if ocr::space(&out, &first.to_string()) {
                out.push(' ');
            }
        } else {
            out += "\r\n";
        }
    }
    out
}
/// Everything in a picture as plain text.
pub fn plain(r: &ocr::Read, breaks: Breaks) -> String {
    let rows = rows_of(&r.lines);
    let end = (rows.len() - 1, rows[rows.len() - 1].chars.len());
    text_of(&rows, ((0, 0), end), breaks)
}
/// The gap closest to a point.
fn spot_at(rows: &[Row], p: (f32, f32)) -> Option<Spot> {
    let ends = |r: &Row| (r.xs.iter().copied().fold(f32::MAX, f32::min), r.xs.iter().copied().fold(f32::MIN, f32::max));
    let off = |r: &Row| {
        let (lo, hi) = ends(r);
        let dy = (r.y - p.1).max(p.1 - r.y - r.h).max(0.0);
        let dx = (lo - p.0).max(p.0 - hi).max(0.0);
        // A row at the same height always beats one that is only closer sideways.
        if dy > 0.0 { 1e6 + dy * 4.0 + dx } else { dx }
    };
    let n = (0..rows.len()).min_by(|a, b| off(&rows[*a]).total_cmp(&off(&rows[*b])))?;
    let xs = &rows[n].xs;
    let k = (0..xs.len()).min_by(|a, b| (xs[*a] - p.0).abs().total_cmp(&(xs[*b] - p.0).abs()))?;
    Some((n, k))
}
fn word_at(rows: &[Row], (n, k): Spot) -> (Spot, Spot) {
    let c = &rows[n].chars;
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
    let k = k.min(c.len().saturating_sub(1));
    if c.is_empty() || !part(c[k]) {
        return ((n, k), (n, (k + 1).min(c.len())));
    }
    let from = c[..k].iter().rposition(|c| !part(*c)).map_or(0, |i| i + 1);
    let to = c[k..].iter().position(|c| !part(*c)).map_or(c.len(), |i| k + i);
    ((n, from), (n, to))
}

/// Paper and ink under a piece of text, taken from the picture itself.
fn colours(px: &Pixels, a: R) -> (Rgba, Rgba) {
    let clamp = |v: f32, m: u32| (v.max(0.0) as u32).min(m - 1);
    let (x0, y0) = (clamp(a.x - 2.0, px.w), clamp(a.y - 2.0, px.h));
    let (x1, y1) = (clamp(a.right() + 2.0, px.w), clamp(a.bottom() + 2.0, px.h));
    let step = (((x1 - x0) * (y1 - y0)) as f32 / 6000.0).sqrt().max(1.0) as usize;
    // Count similar colours together, then average the ones in the biggest pile.
    let mut piles = std::collections::HashMap::<[u8; 3], (f32, f32, f32, f32)>::new();
    let mut total = 0.0;
    for y in (y0..=y1).step_by(step) {
        for x in (x0..=x1).step_by(step) {
            let [b, g, r, _] = px.at(x, y);
            let p = piles.entry([b >> 4, g >> 4, r >> 4]).or_default();
            *p = (p.0 + r as f32, p.1 + g as f32, p.2 + b as f32, p.3 + 1.0);
            total += 1.0;
        }
    }
    let avg = |p: &(f32, f32, f32, f32)| Rgba(p.0 / p.3 / 255.0, p.1 / p.3 / 255.0, p.2 / p.3 / 255.0, 1.0);
    let paper = piles.values().max_by(|a, b| a.3.total_cmp(&b.3)).map_or(Rgba::hex(0xFFFFFF), avg);
    let ink = piles
        .values()
        .filter(|p| p.3 >= total * 0.015)
        .map(avg)
        .max_by(|a, b| a.contrast(paper).total_cmp(&b.contrast(paper)))
        .filter(|c| c.contrast(paper) >= 3.0)
        .unwrap_or(readable(paper));
    (paper, ink.until_contrast(paper, readable(paper), 4.5))
}

/// Font size of a recognised line. Its box only reaches as far as the letters in it do.
fn em(l: &Line) -> f32 {
    let c = || l.words.iter().flat_map(|w| w.text.chars());
    let tall = c().any(|c| c.is_uppercase() || c.is_numeric() || !c.is_ascii() || "bdfhklt".contains(c));
    let deep = c().any(|c| "gjpqy,;()".contains(c));
    let unspaced = c().any(ocr::unspaced);
    l.area().h / if unspaced { 0.9 } else { 0.5 + 0.23 * tall as u8 as f32 + 0.2 * deep as u8 as f32 }
}

/// Fit translated paragraphs over the originals and work out where their letters ended up.
fn lay(s: &Surface, px: &Pixels, lines: &[Line], texts: &[String], c: &Config, t: &Theme) -> (Vec<Patch>, Vec<Row>) {
    let count = lines.last().map_or(0, |l| l.block + 1);
    let area = |b: usize| {
        let a = lines.iter().filter(|l| l.block == b).map(Line::area);
        a.reduce(|a, b| {
            let (x, y) = (a.x.min(b.x), a.y.min(b.y));
            r(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
        })
    };
    let areas: Vec<R> = (0..count).map(|b| area(b).unwrap_or_default()).collect();
    let middle = |mut v: Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(16.0)
    };
    let sizes: Vec<f32> = (0..count).map(|b| middle(lines.iter().filter(|l| l.block == b).map(em).collect())).collect();
    let (mut patches, mut rows) = (vec![], vec![]);
    for (b, text) in texts.iter().enumerate().take(count) {
        let a = areas[b];
        // Texts that are nearly the same size were meant to be the same size.
        let near = sizes.iter().copied().filter(|s| (s / sizes[b] - 1.0).abs() < 0.16).collect();
        let high = middle(near).max(6.0);
        // Longer wording may run into empty space on the right, up to the next text.
        let next = areas.iter().enumerate().filter(|(n, o)| *n != b && o.y < a.bottom() && o.bottom() > a.y && o.x > a.right());
        let limit = next.map(|(_, o)| o.x - high * 0.6).fold(px.w as f32 - 2.0, f32::min);
        let wide = (limit - a.x).clamp(a.w, (a.w * 2.2).max(a.w + high * 6.0));
        let under = areas.iter().enumerate().filter(|(n, o)| *n != b && o.x < a.right() && o.right() > a.x && o.y >= a.bottom());
        let floor = under.map(|(_, o)| o.y).fold(px.h as f32, f32::min);
        let room = (floor - a.y).min(a.h + high * 0.6);
        let make = |size: f32, w: f32| s.gfx.layout(text, Ts { wrap: true, top: true, ..ts(size, 400) }, w, 10_000.0).ok();
        let fits = |l: &IDWriteTextLayout| {
            let mut m = Default::default();
            unsafe { l.GetMetrics(&mut m).is_ok() && m.height <= room + high * 0.25 && m.width <= m.layoutWidth + 0.5 }
        };
        let start = high * c.cover_size;
        let mut found = None;
        'size: for n in 0..14 {
            let size = (start * (1.0 - n as f32 * 0.045)).max(6.0);
            for w in [a.w + high * 0.3, wide] {
                found = make(size, w);
                if found.as_ref().is_some_and(fits) {
                    break 'size;
                }
            }
        }
        let Some(layout) = found else { continue };
        let mut m = Default::default();
        unsafe {
            let _ = layout.GetMetrics(&mut m);
        }
        // Line the new text up with the middle of the old.
        let y = if m.height > a.h { (a.y + (a.h - m.height) / 2.0).max(0.0) } else { a.y + (a.h - m.height).min(high * 0.2) };
        let at = (a.x, y);
        let text_area = r(a.x + m.left, y + m.top, m.width, m.height);
        let x1 = a.right().max(text_area.right());
        let y1 = a.bottom().max(text_area.bottom());
        let top = a.y.min(text_area.y);
        let back = grown(r(a.x, top, x1 - a.x, y1 - top), (high * 0.14).max(1.5));
        let (paper, ink) = match c.cover {
            Cover::Match => colours(px, a),
            Cover::Theme => (t.bg.alpha(1.0), t.text),
        };
        rows.extend(letters(&layout, text, at, b));
        patches.push(Patch { back, paper, ink, at, layout });
    }
    (patches, rows)
}
/// Ask the layout where it put each letter.
fn letters(l: &IDWriteTextLayout, text: &str, at: (f32, f32), block: usize) -> Vec<Row> {
    let mut rows: Vec<Row> = vec![];
    let mut pos = 0u32;
    for c in text.chars() {
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        let ok = unsafe { l.HitTestTextPosition(pos, false, &mut x, &mut y, &mut m) }.is_ok();
        pos += c.len_utf16() as u32;
        if !ok {
            continue;
        }
        let (a, b) = (at.0 + x, at.0 + if x > m.left + m.width / 2.0 { m.left } else { m.left + m.width });
        let top = at.1 + m.top;
        match rows.last_mut() {
            Some(r) if (r.y - top).abs() < m.height / 2.0 => {
                r.chars.push(c);
                r.xs.push(b);
            }
            _ => {
                if let Some(r) = rows.last_mut() {
                    r.soft = true;
                }
                rows.push(Row { chars: vec![c], xs: vec![a, b], y: top, h: m.height, block, soft: false });
            }
        }
    }
    rows
}

impl Reader {
    /// Do something slow on another thread and hear about it through a message.
    fn work(&self, h: HWND, f: impl FnOnce(&AtomicBool) -> News + Send + 'static) {
        let (news, cancel, h) = (self.news.clone(), self.cancel.clone(), h.0 as isize);
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let n = f(&cancel);
            news.lock().unwrap().push(n);
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), WM_NEWS, WPARAM(0), LPARAM(0));
                CoUninitialize();
            }
        });
    }
    fn hear(&mut self, h: HWND) {
        let news = std::mem::take(&mut *self.news.lock().unwrap());
        for n in news {
            match n {
                News::Read(Ok(r)) => {
                    self.rows = rows_of(&r.lines);
                    let target = translate::same(&r.lang, self.to.code());
                    self.read = Some(r);
                    self.working = false;
                    if config::get().text_all {
                        self.select_all();
                    }
                    // Recognition languages say little about short texts, so let the translator decide
                    // unless the text was clearly read in the wanted language already.
                    let only = ocr::languages().len() < 2;
                    if std::mem::take(&mut self.eager) && (only || !target) {
                        self.translate(h);
                    }
                }
                News::Read(Err(e)) => (self.error, self.working) = (Some(e), false),
                News::Translated(to, r) => {
                    // The language was changed again in the meantime.
                    if to != self.to {
                        continue;
                    }
                    self.working = false;
                    match r {
                        Ok(d) if translate::same(&d.from, to.code()) && !same_script_pair(&d.from, to.code()) => {
                            (self.translated, self.sel) = (false, None);
                            self.say(&format!("It's already in {}", lang_name(to)));
                        }
                        Ok(d) => {
                            (self.texts, self.from, self.done_for) = (d.texts, d.from, Some(to));
                            (self.translated, self.sel, self.error) = (true, None, None);
                            self.place();
                            let c = config::get();
                            if c.folder_on && c.save_translated {
                                self.ask = Some(To::Folder);
                            }
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
            }
        }
        win::redraw(h);
    }
    fn say(&mut self, t: &str) {
        self.note = Some((t.into(), Instant::now()));
    }
    fn place(&mut self) {
        if let (Some(s), Some(r)) = (&self.surface, &self.read)
            && !self.texts.is_empty()
        {
            // The rows may break in other places now.
            if self.translated {
                (self.sel, self.drag) = (None, false);
            }
            (self.patches, self.other) = lay(s, &self.px, &r.lines, &self.texts, &config::get(), &self.theme);
        }
    }
    fn translate(&mut self, h: HWND) {
        let Some(r) = &self.read else { return };
        if self.done_for == Some(self.to) {
            (self.translated, self.sel, self.working, self.error) = (true, None, false, None);
            return;
        }
        let count = r.lines.last().map_or(0, |l| l.block + 1);
        let texts: Vec<String> = (0..count)
            .map(|b| {
                let rows: Vec<Row> = self.rows.iter().filter(|r| r.block == b).cloned().collect();
                let end = (rows.len() - 1, rows[rows.len() - 1].chars.len());
                text_of(&rows, ((0, 0), end), Breaks::Join)
            })
            .collect();
        (self.working, self.error) = (true, None);
        let (c, to) = ((*config::get()).clone(), self.to);
        self.work(h, move |cancel| News::Translated(to, translate::run(&c, to, &texts, cancel)));
    }
    fn shown(&self) -> &[Row] {
        if self.translated { &self.other } else { &self.rows }
    }
    fn select_all(&mut self) {
        let rows = self.shown();
        self.sel = rows.last().map(|r| ((0, 0), (rows.len() - 1, r.chars.len())));
    }
    fn picked(&self) -> Option<String> {
        self.sel.filter(|(a, b)| a != b).map(|s| text_of(self.shown(), s, config::get().text_breaks)).filter(|t| !t.is_empty())
    }
    /// Copy the selection, or everything when nothing is selected. True when the window should close.
    fn copy(&mut self) -> bool {
        let rows = self.shown();
        let all = rows.last().map(|r| ((0, 0), (rows.len() - 1, r.chars.len())));
        let text = self.picked().or_else(|| all.map(|a| text_of(rows, a, config::get().text_breaks)));
        let Some(t) = text else { return false };
        if !crate::clip::set_text(&t) {
            self.say("The clipboard is busy. Try again");
            return false;
        }
        self.say(if self.picked().is_some() { "Selection copied" } else { "All text copied" });
        config::get().text_close
    }
    /// The picture as it's shown now, with the translation on it.
    fn export(&mut self, to: To) {
        let (Some(s), Some(b)) = (&self.surface, &self.bitmap) else { return };
        let (w, h) = (self.px.w, self.px.h);
        let on = self.translated;
        let px = if on {
            s.picture(w, h, |s| {
                s.image(b, r(0.0, 0.0, w as f32, h as f32), 1.0);
                self.patches.iter().for_each(|p| paint(s, p));
            })
            .and_then(|b| s.read(&b))
            .inspect_err(|e| crate::log(&format!("could not draw the translation: {e}")))
            .ok()
        } else {
            None
        };
        let (src, kind) = (self.src.clone(), if on { Keep::Translated } else { Keep::Snip });
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let png = match (px, on) {
                (Some(p), _) => encode_png(&p).ok(),
                (None, false) if src.ext == "png" => Some(src.data.clone()),
                (None, false) => decode(&src.data, u32::MAX).and_then(|(p, _)| encode_png(&p)).ok(),
                _ => None,
            };
            match png {
                Some(png) => post(Ev::Shot(Box::new(Shot { png, app: src.app.clone(), kind, to }))),
                None => crate::log("could not make the picture to export"),
            }
        });
        self.say(match to {
            To::Clipboard => "Picture copied",
            _ => return,
        });
    }

    fn mouse(&mut self, over: bool) {
        let m = (self.input.x, self.input.y);
        let at = self.canvas.at;
        let p = at.to_pic(m);
        if let Some(from) = self.pan {
            self.canvas.pan(m.0 - from.0, m.1 - from.1);
            self.pan = (!self.input.released).then_some(m);
            return;
        }
        let near = |r: &Row| {
            let (lo, hi) = (r.xs.iter().copied().fold(f32::MAX, f32::min), r.xs.iter().copied().fold(f32::MIN, f32::max));
            grown(crate::gfx::r(lo, r.y, hi - lo, r.h), 3.0 / at.k).has(p.0, p.1)
        };
        self.over_text = over && self.shown().iter().any(near);
        if over && self.input.pressed {
            if held(VK_SPACE) {
                self.pan = Some(m);
                return;
            }
            let Some(s) = spot_at(self.shown(), p) else { return };
            let (n, t, q) = self.clicks;
            let quick = t.elapsed().as_millis() < 450 && (q.0 - m.0).hypot(q.1 - m.1) < 5.0;
            let n = if quick { n % 3 + 1 } else { 1 };
            self.clicks = (n, Instant::now(), m);
            self.drag = n == 1;
            self.sel = Some(match (n, self.sel) {
                (1, Some((a, _))) if held(VK_SHIFT) => (a, s),
                (1, _) => (s, s),
                (2, _) => {
                    // The nearest gap can be behind the letter that was clicked.
                    let row = &self.shown()[s.0];
                    let k = if s.1 > 0 && row.xs[s.1] > p.0 { s.1 - 1 } else { s.1 };
                    word_at(self.shown(), (s.0, k))
                }
                _ => ((s.0, 0), (s.0, self.shown()[s.0].chars.len())),
            });
        } else if self.drag
            && let (Some(s), Some((a, _))) = (spot_at(self.shown(), p), self.sel)
        {
            self.sel = Some((a, s));
        }
        if self.input.released && std::mem::take(&mut self.drag) | (over && self.clicks.0 > 1) {
            if self.sel.is_some_and(|(a, b)| a == b) {
                self.sel = None;
            } else if config::get().text_on_select && let Some(t) = self.picked() {
                self.say(if crate::clip::set_text(&t) { "Selection copied" } else { "The clipboard is busy. Try again" });
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, w: f32, h: HWND) -> bool {
        let (t, s) = (*ui.t, ui.s);
        s.fill(r(0.0, 0.0, w, BAR), 0.0, t.backdrop(t.side));
        s.fill(r(0.0, BAR - 1.0, w, 1.0), 0.0, t.line);
        let ready = !self.rows.is_empty();
        let mut close = false;
        // Copying sits at the right edge, where Done is in the editor.
        let label = if self.picked().is_some() { "Copy selected" } else { "Copy all" };
        let k = ui.m.ramp(hash("ready"), ready as u8 as f32, motion::CONTENT_IN);
        let sheet = ready && ui.sheet(r(0.0, 0.0, w, BAR), k);
        if ready && ui.button("copytext", label, r(w - 122.0, 8.0, 114.0, 32.0), Kind::Primary) {
            close = self.copy();
        }
        if sheet {
            s.unveil();
        }
        let icon = |g: char| move |s: &Surface, a: R, c: Rgba| s.icon(g, a, 15.0, c);
        let what = if self.translated { "translated picture" } else { "picture" };
        let mut x = w - 122.0;
        let mut list = vec![(glyph::SAVE, format!("Save the {what} (Ctrl+S)"), To::File), (glyph::PICTURE, format!("Copy the {what}"), To::Clipboard)];
        if config::get().uploads {
            list.insert(0, (glyph::UPLOAD, format!("Upload the {what}"), To::Upload));
        }
        for (g, tip, to) in list {
            x -= 37.0;
            if ui.tool(&format!("{to:?}"), &tip, false, true, r(x, 7.0, 34.0, 34.0), icon(g)) {
                self.ask = Some(to);
            }
        }
        // Translation on the left.
        if ready {
            let sheet = ui.sheet(r(0.0, 0.0, w, BAR), k);
            let label = if self.translated { "Show original" } else { "Translate" };
            if ui.button("translate", label, r(8.0, 8.0, 116.0, 32.0), Kind::Normal) {
                if self.translated {
                    (self.translated, self.sel) = (false, None);
                } else if !self.working {
                    self.translate(h);
                }
            }
            s.text("to", r(124.0, 0.0, 26.0, BAR), BODY.center(), t.text2);
            let mut n = self.to.index();
            if ui.dropdown("to", &Lang::labels(), &mut n, r(150.0, 8.0, 190.0, 32.0)) {
                self.to = Lang::ITEMS[n].0;
                post(Ev::Config(Box::new(Config { translate_to: self.to, ..(*config::get()).clone() })));
                if self.translated || self.done_for.is_some() || self.working && self.read.is_some() {
                    self.translate(h);
                }
            }
            if sheet {
                s.unveil();
            }
        }
        close
    }
}
fn lang_name(l: Lang) -> &'static str {
    Lang::ITEMS[l.index()].1
}
/// Simplified and traditional Chinese, or the two kinds of Portuguese, are worth translating between.
fn same_script_pair(from: &str, to: &str) -> bool {
    from != to && from.contains('-') && to.contains('-')
}
fn paint(s: &Surface, p: &Patch) {
    s.fill(p.back, 3.0, p.paper);
    s.laid(&p.layout, p.at.0, p.at.1, p.ink);
}

impl View for Reader {
    fn input(&mut self) -> &mut Input {
        &mut self.input
    }
    fn message(&mut self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let k = win::dpi(h);
        let pos = (self.input.x, self.input.y);
        if !self.mem.menu_open() && self.canvas.message(m, w, l, k, pos) {
            win::redraw(h);
            return Some(LRESULT(0));
        }
        match m {
            WM_NEWS => {
                self.hear(h);
                Some(LRESULT(0))
            }
            WM_GETMINMAXINFO => {
                unsafe { (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (MIN_W * k) as i32, y: (320.0 * k) as i32 } };
                Some(LRESULT(0))
            }
            WM_SETCURSOR if l.0 & 0xFFFF == HTCLIENT as isize => {
                let c = if self.pan.is_some() || held(VK_SPACE) { IDC_SIZEALL } else if self.over_text { IDC_IBEAM } else { IDC_ARROW };
                unsafe { SetCursor(LoadCursorW(None, c).ok()) };
                Some(LRESULT(1))
            }
            WM_DESTROY => {
                self.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                None
            }
            win::RETHEME => {
                let c = config::get();
                let new = Theme::resolve(&c, None);
                self.morph = Morph::start(&self.theme, self.morph.take(), new);
                if self.morph.is_none() {
                    self.theme = new;
                    win::dress(h, &self.theme, c.corners, false);
                }
                self.canvas.wheel_zooms = c.ed_wheel == Wheel::Zoom;
                self.place();
                win::redraw(h);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn frame(&mut self, h: HWND) -> Next {
        let morphing = theme::change(&mut self.theme, &mut self.morph, h);
        let (pw, ph) = win::client_px(h);
        let k = win::dpi(h);
        let ok = match &mut self.surface {
            Some(s) => s.resize(pw, ph, k),
            none => Surface::new(h, pw, ph, k).map(|s| *none = Some(s)),
        };
        if let Err(e) = ok {
            crate::log(&format!("text preview could not draw: {e}"));
            return Next::Close;
        }
        let one = 1.0 / k;
        let c = config::get();
        if !std::mem::replace(&mut self.started, true) && c.ed_zoom == StartZoom::Actual {
            self.canvas.actual(one);
        }
        if self.bitmap.is_none() {
            self.bitmap = self.surface.as_ref().and_then(|s| s.bitmap(&self.px).ok());
            if self.bitmap.is_none() {
                return Next::Close;
            }
            self.place();
        }
        if let Some(to) = self.ask.take() {
            self.export(to);
        }
        let (w, ht) = (pw as f32 / k, ph as f32 / k);
        let view = r(0.0, BAR, w, ht - BAR - FOOT);
        if !self.mem.wants_escape() {
            let mut rest = vec![];
            for (key, ctrl, shift) in std::mem::take(&mut self.input.keys) {
                match VIRTUAL_KEY(key) {
                    VK_C if ctrl => {
                        if self.copy() {
                            return Next::Close;
                        }
                    }
                    VK_A if ctrl => self.select_all(),
                    VK_S if ctrl => self.ask = Some(To::File),
                    VK_T if !ctrl && self.translated => (self.translated, self.sel) = (false, None),
                    VK_T if !ctrl && !self.working => self.translate(h),
                    VK_0 | VK_NUMPAD0 if ctrl => self.canvas.fit(),
                    VK_1 | VK_NUMPAD1 if ctrl => self.canvas.actual(one),
                    VK_OEM_PLUS | VK_ADD if ctrl => self.canvas.step(view.mid(), 1.25),
                    VK_OEM_MINUS | VK_SUBTRACT if ctrl => self.canvas.step(view.mid(), 0.8),
                    VK_ESCAPE if self.sel.is_some() => self.sel = None,
                    VK_ESCAPE => return Next::Close,
                    _ => rest.push((key, ctrl, shift)),
                }
            }
            self.input.keys = rest;
        }
        self.canvas.still = self.theme.still;
        self.canvas.layout(view.inset(16.0), self.px.w as f32, self.px.h as f32, one);
        let at = self.canvas.at;
        let s = self.surface.take().unwrap();
        let (mut mem, mut input) = (std::mem::take(&mut self.mem), std::mem::take(&mut self.input));
        let t = self.theme;
        s.begin();
        t.cover(&s, r(0.0, 0.0, w, ht));
        s.clip(view);
        let full = at.rect(r(0.0, 0.0, self.px.w as f32, self.px.h as f32));
        s.fill(grown(full, 1.0), 0.0, t.text.alpha(0.16));
        s.clip(full);
        if let Some(b) = &self.bitmap {
            if at.k > one * 2.5 { s.blocks(b, full) } else { s.image(b, full, 1.0) }
        }
        let (ease, seen) = self.fade;
        if self.translated || ease > 0.01 {
            s.zoomed(at.k, at.x, at.y);
            self.patches.iter().for_each(|p| paint(&s, p));
            s.unzoomed();
            if ease < 0.99 && let Some(b) = &self.bitmap {
                s.image(b, full, 1.0 - ease);
            }
        }
        // Show what can be selected, then what is.
        let span = |row: &Row, a: usize, b: usize| {
            let (x0, x1) = (row.xs[a.min(row.xs.len() - 1)], row.xs[b.min(row.xs.len() - 1)]);
            at.rect(r(x0.min(x1), row.y, (x1 - x0).abs(), row.h))
        };
        let blue = Rgba::hex(0x3B8CFF);
        if c.text_marks {
            for row in &self.rows {
                s.fill(grown(span(row, 0, row.chars.len()), 2.0), 3.0, blue.alpha(0.13 * seen * (1.0 - ease)));
            }
        }
        if let Some((a, b)) = self.sel {
            let (a, b) = (a.min(b), a.max(b));
            for (n, row) in self.shown().iter().enumerate().take(b.0 + 1).skip(a.0) {
                let from = if n == a.0 { a.1 } else { 0 };
                let to = if n == b.0 { b.1 } else { row.chars.len() };
                s.fill(grown(span(row, from, to), 1.0), 2.0, blue.alpha(0.42));
            }
        }
        s.unclip();
        s.unclip();

        let mut ui = Ui::new(&s, &t, &mut mem, &mut input);
        self.fade.0 = ui.m.ease(hash("patches"), self.translated as u8 as f32, 160.0);
        self.fade.1 = ui.m.ease(hash("seen"), (!self.rows.is_empty()) as u8 as f32, 220.0);
        let had = ui.taken();
        let close = self.toolbar(&mut ui, w, h);
        let foot = r(0.0, ht - FOOT, w, FOOT);
        s.fill(foot, 0.0, t.backdrop(t.side));
        let words: usize = self.shown().iter().map(|r| r.chars.iter().collect::<String>().split_whitespace().count()).sum();
        let left = match (&self.read, self.translated) {
            (Some(_), true) => format!("{} to {}", ocr::language_name(&self.from), lang_name(self.done_for.unwrap_or(self.to))),
            (Some(r), _) => format!("{words} {}, read as {}", if words == 1 { "word" } else { "words" }, ocr::language_name(&r.lang)),
            _ => String::new(),
        };
        ui.label(hash("left"), &left, r(14.0, foot.y, w * 0.4, FOOT), CAPTION, t.text2);
        if self.note.as_ref().is_some_and(|n| n.1.elapsed().as_secs_f32() > 2.5) {
            self.note = None;
        }
        // The main thing to say gets a place over the picture; small things stay at the bottom.
        let note = self.note.as_ref().map_or("", |n| &n.0);
        ui.label(hash("note"), note, r(w * 0.4, foot.y, w * 0.2, FOOT), CAPTION.center(), t.text);
        let banner = match (self.working, &self.read, &self.error) {
            (true, None, _) => Some(("Reading the text".to_string(), false)),
            (true, Some(_), _) => Some(("Translating".to_string(), false)),
            (_, _, Some(e)) => Some((e.clone(), true)),
            _ => None,
        };
        let up = ui.m.ramp(hash("banner"), banner.is_some() as u8 as f32, motion::POPOVER);
        if let Some(b) = banner {
            self.said = b;
        }
        if up > 0.0 {
            let ((text, bad), up) = (self.said.clone(), motion::ease(up));
            let sheet = ui.sheet(view, up);
            let tw = (s.measure(&text, BODY, 900.0).0 + 54.0).min(w - 24.0);
            let tw = ui.m.ease(hash("bannerwide"), tw, 140.0);
            let a = r((w - tw) / 2.0, view.bottom() - 52.0 + 10.0 * (1.0 - up), tw, 40.0);
            s.fill(r(a.x - 2.0, a.y, a.w + 4.0, a.h + 4.0), t.rad(9.0, 18.0) + 2.0, Rgba(0.0, 0.0, 0.0, 0.12));
            s.fill(a, t.rad(9.0, 18.0), t.pick(t.bg, |x| x.solid));
            s.stroke(a, t.rad(9.0, 18.0), t.edge, 1.0);
            if bad {
                s.icon(glyph::WARN, r(a.x + 10.0, a.y, 22.0, a.h), 15.0, t.danger);
            } else {
                // Three dots taking turns.
                let beat = self.clicks.1.elapsed().as_secs_f32() * 4.0;
                for n in 0..3 {
                    let k = 0.35 + 0.65 * (beat - n as f32 * 0.8).sin().max(0.0);
                    s.circle(a.x + 15.0 + n as f32 * 7.0, a.mid().1, 2.2, t.accent_text.alpha(k));
                }
            }
            ui.label(hash("said"), &text, r(a.x + 40.0, a.y, a.w - 48.0, a.h), BODY, t.text);
            if sheet {
                s.unveil();
            }
        }
        let fitted = self.canvas.fitted();
        let label = format!("{:.0}%", at.k / one * 100.0);
        let tip = if fitted { "Show actual size (Ctrl+1)" } else { "Fit the window (Ctrl+0)" };
        if ui.tool("zoom", tip, false, true, r(w - 70.0, foot.y + 2.0, 60.0, FOOT - 4.0), |s, a, c| s.text(&label, a, CAPTION.center(), c)) {
            if fitted { self.canvas.actual(one) } else { self.canvas.fit() }
        }
        let over = !had && !ui.taken() && ui.i.inside && view.has(ui.i.x, ui.i.y);
        ui.finish();
        let drawn = s.end();
        let (busy, wake) = (mem.busy || morphing || self.canvas.moving, mem.wake);
        (self.mem, self.input, self.surface) = (mem, input, Some(s));
        if let Err(e) = drawn {
            crate::log(&format!("text preview lost its surface: {e}"));
            (self.surface, self.bitmap) = (None, None);
            self.patches.clear();
            return Next::Now;
        }
        if close {
            return Next::Close;
        }
        let before = (self.sel, self.over_text);
        self.mouse(over);
        if busy || before.0 != self.sel || self.ask.is_some() || self.input.pressed || self.input.released {
            return Next::Now;
        }
        if self.working {
            return Next::After(33);
        }
        match (wake, &self.note) {
            (Some(ms), _) => Next::After(ms),
            (_, Some(_)) => Next::After(400),
            _ => Next::Idle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::Word;
    fn line(y: f32, block: usize, words: &[&str]) -> Line {
        let words = words.iter().enumerate().map(|(n, t)| Word { text: t.to_string(), at: r(n as f32 * 60.0, y, 50.0, 14.0) });
        Line { words: words.collect(), block }
    }
    #[test]
    fn selections_become_text() {
        let rows = rows_of(&[line(0.0, 0, &["Hello", "big"]), line(20.0, 0, &["won-"]), line(40.0, 0, &["der"]), line(80.0, 1, &["End"])]);
        assert_eq!(rows[0].chars.iter().collect::<String>(), "Hello big");
        assert_eq!((rows[0].xs.len(), rows[0].xs[5], rows[0].xs[6]), (10, 50.0, 60.0));
        let all = ((0, 0), (3, 3));
        assert_eq!(text_of(&rows, all, Breaks::Keep), "Hello big\r\nwon-\r\nder\r\nEnd");
        assert_eq!(text_of(&rows, all, Breaks::Join), "Hello big wonder\r\nEnd");
        // Dragging backwards gives the same text.
        assert_eq!(text_of(&rows, ((0, 9), (0, 6)), Breaks::Keep), "big");
    }
    #[test]
    fn pointing_finds_letters_and_words() {
        let rows = rows_of(&[line(0.0, 0, &["Hello", "big"]), line(20.0, 0, &["next"])]);
        assert_eq!(spot_at(&rows, (-20.0, 5.0)), Some((0, 0)));
        assert_eq!(spot_at(&rows, (999.0, 27.0)), Some((1, 4)));
        assert_eq!(word_at(&rows, (0, 2)), ((0, 0), (0, 5)));
        assert_eq!(word_at(&rows, (0, 7)), ((0, 6), (0, 9)));
        assert_eq!(spot_at(&[], (0.0, 0.0)), None);
    }
    #[test]
    fn paper_and_ink_come_from_the_picture() {
        let mut data = [40u8, 30, 20, 255].repeat(60 * 30);
        for x in 10..30 {
            let i = (15 * 60 + x) * 4;
            data[i..i + 4].copy_from_slice(&[230, 230, 230, 255]);
            data[i + 240..i + 244].copy_from_slice(&[230, 230, 230, 255]);
        }
        let (paper, ink) = colours(&Pixels { w: 60, h: 30, data }, r(5.0, 10.0, 40.0, 10.0));
        assert!(paper.luma() < 0.05 && ink.luma() > 0.5);
    }
}
