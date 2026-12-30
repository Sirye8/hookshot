//! The picture editor. The picture and every drawing on it stay separate until it's sent out,
//! so anything can still be moved, changed or undone.
use crate::{
    app::{Ev, Snip, post},
    canvas::{Canvas, held},
    config::{self, BlurStyle, Choice, Config, StartTool, StartZoom, Wheel},
    gfx::*,
    marks::{Doc, Mark, P, Tool, grown, rect},
    motion,
    theme::{self, Morph, Theme},
    ui::*,
    win,
    win::{Next, View},
};
use Tool::*;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    Graphics::{
        Direct2D::ID2D1Bitmap1,
        Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
    },
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows::core::{PCWSTR, w};

/// What the editor hands to the rest of the app.
pub struct Out {
    /// Which editor window, and which of its versions. Older versions can arrive late.
    pub editor: u64,
    pub rev: u64,
    pub src: Arc<Snip>,
    pub png: Vec<u8>,
    pub changed: bool,
    pub why: Why,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Why {
    /// Something was drawn; keep the clipboard up to date.
    Change,
    Copy,
    Save,
    Upload,
    Done,
}

/// Same order as `config::TOOL_KEYS` and the settings page.
pub const TOOLS: [(Tool, &str, StartTool); 12] = [
    (Move, "Select and move", StartTool::Move),
    (Crop, "Crop", StartTool::Crop),
    (Pen, "Pen", StartTool::Pen),
    (Marker, "Highlighter", StartTool::Marker),
    (Arrow, "Arrow", StartTool::Arrow),
    (Line, "Line", StartTool::Line),
    (Box, "Box", StartTool::Box),
    (Ellipse, "Circle", StartTool::Ellipse),
    (Text, "Text", StartTool::Text),
    (Step, "Numbered steps", StartTool::Step),
    (Blur, "Blur", StartTool::Blur),
    (Eraser, "Eraser", StartTool::Eraser),
];
pub const COLORS: [(u32, &str); 8] = [
    (0xE5484D, "Red"),
    (0xF5A524, "Orange"),
    (0xFFD84D, "Yellow"),
    (0x30A46C, "Green"),
    (0x2F7DE1, "Blue"),
    (0xE255A1, "Pink"),
    (0x111214, "Black"),
    (0xFFFFFF, "White"),
];

enum Drag {
    Draw,
    Move { from: P, mark: Rc<Mark> },
    /// An edge or corner of the selected mark.
    Grip { edge: (i8, i8), mark: Rc<Mark> },
    /// One end of a line or arrow.
    End(usize),
    Crop { edge: (i8, i8), from: P, old: R },
    Erase,
    Pan(P),
}
/// `Drag::Crop` with this edge moves the whole frame.
const WHOLE: (i8, i8) = (2, 2);

#[derive(Clone, Copy, PartialEq)]
enum Turn {
    Right,
    Across,
    Down,
}

pub struct Editor {
    id: u64,
    src: Arc<Snip>,
    doc: Doc,
    past: Vec<Doc>,
    next: Vec<Doc>,
    /// The state before the change in progress.
    before: Option<Doc>,
    bitmap: Option<(Rc<Pixels>, ID2D1Bitmap1)>,
    surface: Option<Surface>,
    theme: Theme,
    morph: Option<Morph>,
    mem: Mem,
    input: Input,
    canvas: Canvas,
    tool: Tool,
    draft: Option<Mark>,
    sel: Option<usize>,
    drag: Option<Drag>,
    /// Caret position while a text is being written.
    caret: Option<usize>,
    crop: Option<R>,
    dropper: bool,
    /// The current pen, colours and so on. Saved when the window closes.
    style: Config,
    dirty: Option<Instant>,
    rev: u64,
    copied: bool,
    cursor: PCWSTR,
    /// A turn or flip asked for while drawing the last frame.
    pending: Option<Turn>,
    started: bool,
    /// The picture is still turning or flipping over, since when.
    spin: Option<(Turn, Instant)>,
    /// The last tool that had options, and the last crop, for while they fade away.
    had: (Tool, R),
    /// The result couldn't be made once already; don't keep the window from closing twice.
    stuck: bool,
}

const BAR: f32 = 48.0;
const FOOT: f32 = 26.0;
const PILL: f32 = 60.0;
const MIN_W: f32 = 940.0;

pub fn open(src: Arc<Snip>) -> windows::core::Result<HWND> {
    static N: AtomicU64 = AtomicU64::new(1);
    let (px, _) = decode(&src.data, 16_000)?;
    let c = config::get();
    let theme = Theme::resolve(&c, None);
    let (info, k) = win::monitor_info(unsafe { MonitorFromPoint(win::cursor(), MONITOR_DEFAULTTONEAREST) });
    let a = info.rcWork;
    let (aw, ah) = ((a.right - a.left) as f32, (a.bottom - a.top) as f32);
    let w = (px.w as f32 + 48.0 * k).clamp(MIN_W * k, (aw * 0.92).max(MIN_W * k)).min(aw) as i32;
    let h = (px.h as f32 + (BAR + FOOT + PILL + 72.0) * k).clamp(520.0 * k, (ah * 0.92).max(520.0 * k)).min(ah) as i32;
    let (x, y) = ((a.left + a.right - w) / 2, (a.top + a.bottom - h) / 2);
    let start = if c.ed_tool == StartTool::Last { c.ed_last } else { c.ed_tool };
    let e = Rc::new(RefCell::new(Editor {
        id: N.fetch_add(1, Ordering::Relaxed),
        src,
        doc: Doc { base: Rc::new(px), marks: vec![] },
        past: vec![],
        next: vec![],
        before: None,
        bitmap: None,
        surface: None,
        theme,
        morph: None,
        mem: Mem::default(),
        input: Input::default(),
        canvas: Canvas::new(c.ed_wheel == Wheel::Zoom),
        tool: TOOLS.iter().find(|t| t.2 == start).map_or(Pen, |t| t.0),
        draft: None,
        sel: None,
        drag: None,
        caret: None,
        crop: None,
        dropper: false,
        style: (*c).clone(),
        dirty: None,
        rev: 0,
        copied: false,
        cursor: IDC_ARROW,
        pending: None,
        started: false,
        stuck: false,
        spin: None,
        had: (Pen, R::default()),
    }));
    let at = RECT { left: x, top: y, right: x + w, bottom: y + h };
    let hwnd = win::create(e, w!("Edit snip"), WINDOW_EX_STYLE(0), WS_OVERLAPPEDWINDOW, at)?;
    win::dress(hwnd, &theme, c.corners, false);
    unsafe {
        let _ = ShowWindow(hwnd, if c.ed_max { SW_SHOWMAXIMIZED } else { SW_SHOW });
        let _ = SetForegroundWindow(hwnd);
    }
    win::redraw(hwnd);
    Ok(hwnd)
}

/// Which edge of a rectangle is under the mouse: -1, 0 or 1 on each axis.
fn grip(a: R, p: P, slack: f32) -> Option<(i8, i8)> {
    if !grown(a, slack).has(p.0, p.1) {
        return None;
    }
    // On tiny boxes, keep some middle to grab.
    let s = |len: f32| slack.min(len / 3.0).max(slack / 3.0);
    let side = |v: f32, lo: f32, hi: f32, s: f32| if v < lo + s { -1 } else if v > hi - s { 1 } else { 0 };
    let e = (side(p.0, a.x, a.right(), s(a.w)), side(p.1, a.y, a.bottom(), s(a.h)));
    (e != (0, 0)).then_some(e)
}
fn pulled(a: R, edge: (i8, i8), p: P) -> (P, P) {
    let (mut lo, mut hi) = ((a.x, a.y), (a.right(), a.bottom()));
    match edge.0 {
        -1 => lo.0 = p.0,
        1 => hi.0 = p.0,
        _ => {}
    }
    match edge.1 {
        -1 => lo.1 = p.1,
        1 => hi.1 = p.1,
        _ => {}
    }
    (lo, hi)
}
/// Keep a line level, upright or at 45 degrees.
fn straight(a: P, p: P) -> P {
    let (dx, dy) = (p.0 - a.0, p.1 - a.1);
    let step = std::f32::consts::FRAC_PI_4;
    let at = (dy.atan2(dx) / step).round() * step;
    let long = dx * at.cos() + dy * at.sin();
    (a.0 + long * at.cos(), a.1 + long * at.sin())
}
fn edge_cursor(e: (i8, i8)) -> PCWSTR {
    match e {
        (0, _) => IDC_SIZENS,
        (_, 0) => IDC_SIZEWE,
        (a, b) if a == b => IDC_SIZENWSE,
        _ => IDC_SIZENESW,
    }
}
fn corners(a: R) -> [P; 4] {
    [(a.x, a.y), (a.right(), a.y), (a.x, a.bottom()), (a.right(), a.bottom())]
}

impl Editor {
    fn begin(&mut self) {
        if self.before.is_none() {
            self.before = Some(self.doc.clone());
        }
    }
    /// The change in progress is finished: make it one step to undo.
    fn commit(&mut self) {
        if let Some(b) = self.before.take() {
            self.past.push(b);
            if self.past.len() > 100 {
                self.past.remove(0);
            }
            self.next.clear();
            self.touch();
        }
    }
    fn touch(&mut self) {
        self.dirty = Some(Instant::now());
        self.copied = false;
    }
    fn change(&mut self, new: Doc) {
        self.begin();
        self.doc = new;
        self.commit();
    }
    fn step(&mut self, back: bool) {
        self.end_text();
        let (from, to) = if back { (&mut self.past, &mut self.next) } else { (&mut self.next, &mut self.past) };
        if let Some(d) = from.pop() {
            to.push(std::mem::replace(&mut self.doc, d));
            (self.sel, self.drag, self.draft, self.before) = (None, None, None, None);
            self.crop = (self.tool == Crop).then(|| self.doc.area());
            self.touch();
        }
    }
    fn end_text(&mut self) {
        if self.caret.take().is_none() {
            return;
        }
        if let Some(i) = self.sel.take()
            && self.doc.marks[i].empty()
        {
            self.doc.marks.remove(i);
        }
        // A text that was started but never written isn't worth an undo step.
        let same = self.before.as_ref().is_some_and(|b| {
            b.marks.len() == self.doc.marks.len() && b.marks.iter().zip(&self.doc.marks).all(|(a, b)| Rc::ptr_eq(a, b))
        });
        if same { self.before = None } else { self.commit() }
    }
    fn pick(&mut self, t: Tool) {
        self.end_text();
        (self.tool, self.sel, self.dropper) = (t, None, false);
        self.crop = (t == Crop).then(|| self.doc.area());
    }
    fn apply_crop(&mut self) {
        if let Some(a) = self.crop.take()
            && a != self.doc.area()
        {
            self.change(self.doc.cropped(a));
            self.canvas.fit();
            self.canvas.carry((a.x, a.y));
        }
        self.pick(Move);
    }
    /// Turning bakes the drawings in; undo brings them back one by one.
    fn turn(&mut self, how: Turn) {
        self.end_text();
        if let Some(p) = self.render() {
            let p = match how {
                Turn::Right => p.turned(),
                Turn::Across => p.flipped(true),
                Turn::Down => p.flipped(false),
            };
            self.change(Doc { base: Rc::new(p), marks: vec![] });
            self.sel = None;
            self.crop = (self.tool == Crop).then(|| self.doc.area());
            self.canvas.fit();
            self.spin = (!self.theme.still).then(|| (how, Instant::now()));
        }
    }
    fn bitmap(&mut self) -> Option<ID2D1Bitmap1> {
        let s = self.surface.as_ref()?;
        if self.bitmap.as_ref().is_none_or(|b| !Rc::ptr_eq(&b.0, &self.doc.base)) {
            let b = s.bitmap(&self.doc.base).inspect_err(|e| crate::log(&format!("editor could not load the picture: {e}"))).ok()?;
            self.bitmap = Some((self.doc.base.clone(), b));
        }
        self.bitmap.as_ref().map(|b| b.1.clone())
    }
    /// The finished picture.
    fn render(&mut self) -> Option<Pixels> {
        if self.doc.marks.is_empty() {
            return Some((*self.doc.base).clone());
        }
        let b = self.bitmap()?;
        let (s, d) = (self.surface.as_ref()?, &self.doc);
        s.picture(d.base.w, d.base.h, |s| d.paint(s, &b, self.style.ed_step as usize, false))
            .and_then(|b| s.read(&b))
            .inspect_err(|e| crate::log(&format!("editor could not draw the result: {e}")))
            .ok()
    }
    /// Hand the current picture over. False when it couldn't be made.
    fn send(&mut self, why: Why) -> bool {
        self.end_text();
        let Some(px) = self.render() else {
            // Not again and again for the same change. Closing works the second time.
            (self.dirty, self.copied) = (None, false);
            return std::mem::replace(&mut self.stuck, true) && why == Why::Done;
        };
        self.dirty = None;
        self.rev += 1;
        let (editor, rev, src, changed) = (self.id, self.rev, self.src.clone(), !self.past.is_empty());
        std::thread::spawn(move || {
            unsafe {
                use windows::Win32::System::Com::*;
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            // Untouched pictures go out exactly as they came in.
            let png = if changed || src.ext != "png" { encode_png(&px).map_err(|e| e.to_string()) } else { Ok(src.data.clone()) };
            match png {
                Ok(png) => post(Ev::Edited(std::boxed::Box::new(Out { editor, rev, src, png, changed, why }))),
                Err(e) => crate::log(&format!("editor could not encode the result: {e}")),
            }
        });
        true
    }
    /// Remember the tools for next time.
    fn leave(&mut self) {
        let (s, c) = (&self.style, config::get());
        let last = TOOLS.iter().find(|t| t.0 == self.tool).map_or(StartTool::Pen, |t| t.2);
        let mut new = Config { ed_last: last, ed_custom: s.ed_custom, ..(*c).clone() };
        if c.ed_remember {
            (new.ed_color, new.ed_size, new.ed_fill, new.ed_label) = (s.ed_color, s.ed_size, s.ed_fill, s.ed_label);
            (new.ed_blur, new.ed_cell) = (s.ed_blur, s.ed_cell);
        }
        post(Ev::Config(std::boxed::Box::new(new)));
    }

    fn remove(&mut self) {
        if let Some(i) = self.sel.take() {
            self.begin();
            self.doc.marks.remove(i);
            self.commit();
        }
    }
    /// Change the look of the selected drawing. One drag on a slider is one step to undo.
    fn restyle(&mut self, s: Option<&Surface>, f: impl Fn(&mut Mark)) {
        if let Some(i) = self.sel {
            self.begin();
            let mut m = (*self.doc.marks[i]).clone();
            f(&mut m);
            m.cells.take();
            if let Some(s) = s.or(self.surface.as_ref()) {
                m.measure(s);
            }
            self.doc.marks[i] = Rc::new(m);
            if self.caret.is_none() && !held(VK_LBUTTON) {
                self.commit();
            }
        }
    }
    fn recolor(&mut self, s: Option<&Surface>, c: u32) {
        self.style.ed_color = c;
        self.restyle(s, |m| m.color = Rgba::hex(c));
    }
    fn new_mark(&self, p: P) -> Mark {
        let c = &self.style;
        Mark {
            tool: self.tool,
            pts: if matches!(self.tool, Pen | Marker | Text | Step) { vec![p] } else { vec![p, p] },
            color: Rgba::hex(c.ed_color),
            size: c.ed_size,
            alpha: c.ed_marker,
            smooth: c.ed_smooth,
            fill: c.ed_fill,
            label: c.ed_label,
            text: String::new(),
            dims: (0.0, 0.0),
            blur: (c.ed_blur, c.ed_cell),
            cells: RefCell::new(None),
        }
    }

    /// Typing into the selected text. Leaves the keys it has no use for.
    fn write(&mut self, keys: &mut Vec<(u16, bool, bool)>, chars: &str) {
        let (Some(mut at), Some(i)) = (self.caret, self.sel) else { return };
        let mut t: Vec<char> = self.doc.marks[i].text.chars().collect();
        let old = t.clone();
        at = at.min(t.len());
        let (mut add, mut end) = (String::new(), false);
        let start = |t: &[char], at: usize| t[..at].iter().rposition(|c| *c == '\n').map_or(0, |n| n + 1);
        let stop = |t: &[char], at: usize| t[at..].iter().position(|c| *c == '\n').map_or(t.len(), |n| at + n);
        keys.retain(|&(k, ctrl, _)| {
            match VIRTUAL_KEY(k) {
                VK_LEFT => at = at.saturating_sub(1),
                VK_RIGHT => at = (at + 1).min(t.len()),
                VK_HOME => at = start(&t, at),
                VK_END => at = stop(&t, at),
                VK_UP => {
                    let s = start(&t, at);
                    at = if s == 0 { 0 } else { (start(&t, s - 1) + at - s).min(s - 1) };
                }
                VK_DOWN => {
                    let (s, e) = (start(&t, at), stop(&t, at));
                    at = if e == t.len() { e } else { (e + 1 + at - s).min(stop(&t, e + 1)) };
                }
                VK_BACK if at > 0 => {
                    at -= 1;
                    t.remove(at);
                }
                VK_DELETE if at < t.len() => {
                    t.remove(at);
                }
                VK_RETURN if ctrl => end = true,
                VK_RETURN => {
                    t.insert(at, '\n');
                    at += 1;
                }
                VK_V if ctrl => add += &crate::clip::get_text().unwrap_or_default().replace("\r\n", "\n"),
                VK_ESCAPE => end = true,
                _ => return ctrl,
            }
            false
        });
        add.extend(chars.chars().filter(|c| !c.is_control()));
        for c in add.chars().filter(|c| *c == '\n' || !c.is_control()) {
            if t.len() < 4000 {
                t.insert(at, c);
                at += 1;
            }
        }
        self.caret = Some(at);
        if t != old {
            let mut m = (*self.doc.marks[i]).clone();
            m.text = t.into_iter().collect();
            if let Some(s) = &self.surface {
                m.measure(s);
            }
            self.doc.marks[i] = Rc::new(m);
        }
        if end {
            self.end_text();
        }
    }

    fn keys(&mut self, mid: P, one: f32) -> Option<Why> {
        let mut keys = std::mem::take(&mut self.input.keys);
        let chars = std::mem::take(&mut self.input.chars);
        if self.caret.is_some() {
            self.write(&mut keys, &chars);
        }
        let (mut out, mut rest) = (None, vec![]);
        for (k, ctrl, shift) in keys {
            let key = VIRTUAL_KEY(k);
            match key {
                VK_Z if ctrl => self.step(!shift),
                VK_Y if ctrl => self.step(false),
                VK_C if ctrl => out = Some(Why::Copy),
                VK_S if ctrl => out = Some(Why::Save),
                VK_U if ctrl => out = Some(Why::Upload),
                VK_RETURN if ctrl => out = Some(Why::Done),
                VK_0 | VK_NUMPAD0 if ctrl => self.canvas.fit(),
                VK_1 | VK_NUMPAD1 if ctrl => self.canvas.actual(one),
                VK_OEM_PLUS | VK_ADD if ctrl => self.canvas.step(mid, 1.25),
                VK_OEM_MINUS | VK_SUBTRACT if ctrl => self.canvas.step(mid, 0.8),
                _ if ctrl => {}
                VK_RETURN if self.crop.is_some() && !self.mem.keyboard => self.apply_crop(),
                // Escape takes back one thing at a time before it closes the window.
                VK_ESCAPE if self.drag.is_some() => {
                    (self.drag, self.draft) = (None, None);
                    if let Some(b) = self.before.take() {
                        self.doc = b;
                    }
                }
                VK_ESCAPE if self.dropper => self.dropper = false,
                VK_ESCAPE if self.crop.is_some() => self.pick(Move),
                VK_ESCAPE if self.sel.is_some() => self.sel = None,
                VK_ESCAPE => out = Some(Why::Done),
                VK_DELETE | VK_BACK => self.remove(),
                VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if self.sel.is_some() && !self.mem.keyboard => {
                    let n = if shift { 10.0 } else { 1.0 };
                    let d = match key {
                        VK_LEFT => (-n, 0.0),
                        VK_RIGHT => (n, 0.0),
                        VK_UP => (0.0, -n),
                        _ => (0.0, n),
                    };
                    let i = self.sel.unwrap();
                    self.begin();
                    self.doc.marks[i] = Rc::new(self.doc.marks[i].moved(d.0, d.1));
                    self.commit();
                }
                VK_OEM_4 | VK_OEM_6 => {
                    let v = (self.style.ed_size + if key == VK_OEM_4 { -1.0 } else { 1.0 }).clamp(1.0, 40.0);
                    self.style.ed_size = v;
                    self.restyle(None, |m| m.size = v);
                }
                _ => {
                    let letter = (0x41..=0x5A).contains(&k).then_some(k as u8 as char);
                    if let Some(n) = letter.and_then(|l| self.style.ed_keys.chars().position(|x| x == l)) {
                        self.pick(TOOLS[n].0);
                    } else if (0x31..=0x38).contains(&k) {
                        self.recolor(None, COLORS[k as usize - 0x31].0);
                    } else {
                        rest.push((k, ctrl, shift));
                    }
                }
            }
        }
        self.input.keys = rest;
        out
    }

    /// Mouse on the picture. `over` is false while a button or menu has it.
    fn mouse(&mut self, over: bool) {
        let at = self.canvas.at;
        let m = (self.input.x, self.input.y);
        let p = at.to_pic(m);
        let slack = 7.0 / at.k;
        let shift = held(VK_SHIFT);
        let space = held(VK_SPACE) && self.caret.is_none();
        let (pw, ph) = (self.doc.base.w as f32, self.doc.base.h as f32);
        let top = self.doc.marks.iter().rposition(|k| k.hit(p, slack));
        // What a press here would grab.
        self.cursor = match self.tool {
            _ if !over => IDC_ARROW,
            _ if space => IDC_SIZEALL,
            _ if self.dropper => IDC_CROSS,
            Crop => match self.crop {
                Some(a) => match grip(a, p, slack * 1.6) {
                    Some(e) => edge_cursor(e),
                    None if a.has(p.0, p.1) && a != self.doc.area() => IDC_SIZEALL,
                    None => IDC_CROSS,
                },
                None => IDC_CROSS,
            },
            Move => {
                let edge = self.sel.map(|i| &self.doc.marks[i]).filter(|k| k.boxed()).and_then(|k| grip(k.bounds(), p, slack));
                match edge {
                    Some(e) => edge_cursor(e),
                    None if top.is_some() => IDC_SIZEALL,
                    None => IDC_ARROW,
                }
            }
            Text => IDC_IBEAM,
            _ => IDC_CROSS,
        };

        if over && self.input.pressed && self.drag.is_none() {
            if space {
                self.drag = Some(Drag::Pan(m));
            } else if self.dropper {
                let (x, y) = ((p.0.max(0.0) as u32).min(self.doc.base.w - 1), (p.1.max(0.0) as u32).min(self.doc.base.h - 1));
                let [b, g, r, _] = self.doc.base.at(x, y);
                let c = (r as u32) << 16 | (g as u32) << 8 | b as u32;
                (self.style.ed_custom, self.dropper) = (c, false);
                self.recolor(None, c);
            } else {
                self.press(p, slack, top);
            }
        }
        match &self.drag {
            None => {}
            Some(Drag::Pan(from)) => {
                self.canvas.pan(m.0 - from.0, m.1 - from.1);
                self.cursor = IDC_SIZEALL;
                self.drag = Some(Drag::Pan(m));
            }
            Some(Drag::Draw) => {
                if let Some(d) = &mut self.draft {
                    let a = d.pts[0];
                    match d.tool {
                        Pen | Marker if shift => d.pts = vec![a, straight(a, p)],
                        Pen | Marker => {
                            let q = d.pts[d.pts.len() - 1];
                            if (p.0 - q.0).hypot(p.1 - q.1) > 0.8 / at.k {
                                d.pts.push(p);
                            }
                        }
                        Step => d.pts[0] = p,
                        Arrow | Line => d.pts[1] = if shift { straight(a, p) } else { p },
                        _ => {
                            let side = (p.0 - a.0).abs().max((p.1 - a.1).abs());
                            let square = (a.0 + side * (p.0 - a.0).signum(), a.1 + side * (p.1 - a.1).signum());
                            d.pts[1] = if shift { square } else { p };
                            d.cells.take();
                        }
                    }
                }
            }
            Some(Drag::Move { from, mark }) => {
                let (dx, dy) = (p.0 - from.0, p.1 - from.1);
                let new = Rc::new(mark.moved(dx, dy));
                if let Some(i) = self.sel
                    && (self.before.is_some() || dx.hypot(dy) * at.k > 3.0)
                {
                    self.begin();
                    self.doc.marks[i] = new;
                }
            }
            Some(Drag::Grip { edge, mark }) => {
                let (a, b) = pulled(mark.bounds(), *edge, p);
                let mut k = (**mark).clone();
                (k.pts, self.cursor) = (vec![a, b], edge_cursor(*edge));
                k.cells.take();
                if let Some(i) = self.sel {
                    self.begin();
                    self.doc.marks[i] = Rc::new(k);
                }
            }
            Some(Drag::End(n)) => {
                let n = *n;
                if let Some(i) = self.sel {
                    self.begin();
                    let mut k = (*self.doc.marks[i]).clone();
                    k.pts[n] = if shift { straight(k.pts[1 - n], p) } else { p };
                    self.doc.marks[i] = Rc::new(k);
                }
            }
            Some(Drag::Crop { edge, from, old }) => {
                self.crop = Some(if *edge == WHOLE {
                    let x = (old.x + p.0 - from.0).clamp(0.0, pw - old.w);
                    let y = (old.y + p.1 - from.1).clamp(0.0, ph - old.h);
                    r(x.round(), y.round(), old.w, old.h)
                } else {
                    let (a, b) = pulled(*old, *edge, (p.0.clamp(0.0, pw), p.1.clamp(0.0, ph)));
                    let a = rect(a, b);
                    let (x, y) = (a.x.round().min(pw - 1.0), a.y.round().min(ph - 1.0));
                    r(x, y, (a.right().round() - x).max(1.0), (a.bottom().round() - y).max(1.0))
                });
            }
            Some(Drag::Erase) => {
                if let Some(i) = top {
                    self.begin();
                    self.doc.marks.remove(i);
                }
            }
        }
        if self.input.released && self.drag.take().is_some() {
            if let Some(d) = self.draft.take()
                && !d.empty()
            {
                self.begin();
                self.doc.marks.push(Rc::new(d));
            }
            // A click without a drag leaves no area to keep.
            if let Some(a) = self.crop
                && a.w * at.k < 4.0
                && a.h * at.k < 4.0
            {
                self.crop = Some(self.doc.area());
            }
        }
    }
    fn press(&mut self, p: P, slack: f32, top: Option<usize>) {
        let count = self.doc.marks.len();
        let writing = self.caret.is_some();
        self.end_text();
        // Leaving an empty text removes it, so `top` may point at the wrong one now.
        let top = if count == self.doc.marks.len() { top } else { self.doc.marks.iter().rposition(|k| k.hit(p, slack)) };
        match self.tool {
            Move => {
                if let Some(k) = self.sel.map(|i| self.doc.marks[i].clone()) {
                    let close = |q: &P| (q.0 - p.0).hypot(q.1 - p.1) < slack * 1.4;
                    if matches!(k.tool, Arrow | Line) && let Some(n) = k.pts.iter().position(close) {
                        self.drag = Some(Drag::End(n));
                        return;
                    }
                    if k.boxed() && let Some(edge) = grip(k.bounds(), p, slack) {
                        self.drag = Some(Drag::Grip { edge, mark: k });
                        return;
                    }
                }
                self.sel = top;
                self.drag = Some(match top {
                    Some(i) => Drag::Move { from: p, mark: self.doc.marks[i].clone() },
                    None => Drag::Pan((self.input.x, self.input.y)),
                });
                if let Some(m) = top.map(|i| &self.doc.marks[i]) {
                    let s = &mut self.style;
                    (s.ed_color, s.ed_size, s.ed_fill, s.ed_label) = (m.color.to_hex(), m.size, m.fill, m.label);
                    (s.ed_blur, s.ed_cell) = m.blur;
                }
            }
            Crop => {
                let old = self.crop.unwrap_or(self.doc.area());
                self.drag = Some(match grip(old, p, slack * 1.6) {
                    Some(edge) => Drag::Crop { edge, from: p, old },
                    None if old.has(p.0, p.1) && old != self.doc.area() => Drag::Crop { edge: WHOLE, from: p, old },
                    // Draw a new area.
                    None => {
                        let q = (p.0.clamp(0.0, self.doc.base.w as f32), p.1.clamp(0.0, self.doc.base.h as f32));
                        Drag::Crop { edge: (1, 1), from: p, old: r(q.0, q.1, 0.0, 0.0) }
                    }
                });
            }
            Text => {
                let Some(s) = &self.surface else { return };
                if let Some(i) = top.filter(|i| self.doc.marks[*i].tool == Text) {
                    let at = self.doc.marks[i].caret_at(s, p);
                    self.begin();
                    (self.sel, self.caret) = (Some(i), Some(at));
                } else if !writing {
                    let mut m = self.new_mark(p);
                    m.measure(s);
                    m.pts[0].1 -= m.dims.1 / 2.0;
                    self.begin();
                    self.doc.marks.push(Rc::new(m));
                    (self.sel, self.caret) = (Some(self.doc.marks.len() - 1), Some(0));
                }
            }
            Eraser => self.drag = Some(Drag::Erase),
            _ => {
                self.draft = Some(self.new_mark(p));
                self.drag = Some(Drag::Draw);
            }
        }
    }

    /// Handles and outlines, drawn on top of the picture at their own size.
    fn overlay(&self, s: &Surface, t: &Theme) {
        let at = self.canvas.at;
        let (white, dark) = (Rgba::hex(0xFFFFFF), Rgba(0.0, 0.0, 0.0, 0.35));
        let dot = |p: P| {
            s.circle(p.0, p.1, 5.5, dark);
            s.circle(p.0, p.1, 4.5, white);
            s.circle(p.0, p.1, 3.0, t.accent);
        };
        if let Some(a) = self.crop {
            let full = at.rect(self.doc.area());
            let a = at.rect(a);
            let shade = Rgba(0.0, 0.0, 0.0, 0.55);
            s.fill(r(full.x, full.y, full.w, a.y - full.y), 0.0, shade);
            s.fill(r(full.x, a.bottom(), full.w, full.bottom() - a.bottom()), 0.0, shade);
            s.fill(r(full.x, a.y, a.x - full.x, a.h), 0.0, shade);
            s.fill(r(a.right(), a.y, full.right() - a.right(), a.h), 0.0, shade);
            if matches!(self.drag, Some(Drag::Crop { .. })) {
                for n in [1.0 / 3.0, 2.0 / 3.0] {
                    s.fill(r(a.x + a.w * n, a.y, 1.0, a.h), 0.0, white.alpha(0.35));
                    s.fill(r(a.x, a.y + a.h * n, a.w, 1.0), 0.0, white.alpha(0.35));
                }
            }
            s.stroke(grown(a, 1.0), 0.0, white, 1.0);
            let l = 16.0f32.min(a.w / 2.0).min(a.h / 2.0);
            for (x, y) in corners(a) {
                let (dx, dy) = (if x > a.x { -l } else { l }, if y > a.y { -l } else { l });
                let p = [(x + dx, y), (x, y), (x, y + dy)];
                s.path(&p, 5.0, dark, false);
                s.path(&p, 3.0, white, false);
            }
        }
        if let Some(m) = self.sel.map(|i| &self.doc.marks[i]) {
            let a = at.rect(m.bounds());
            if matches!(m.tool, Arrow | Line) {
                m.pts.iter().for_each(|p| dot(at.to_view(*p)));
            } else {
                let a = grown(a, if m.boxed() || m.tool == Text { 1.0 } else { m.width() * at.k / 2.0 + 3.0 });
                s.stroke(a, 3.0, dark, 2.5);
                s.stroke(a, 3.0, t.accent, 1.5);
                if m.boxed() {
                    corners(a).into_iter().for_each(dot);
                }
            }
            if let Some(c) = self.caret {
                let c = at.rect(m.caret_box(s, c));
                s.fill(r(c.x - 1.5, c.y, 3.0, c.h), 1.0, Rgba(0.0, 0.0, 0.0, 0.45));
                s.fill(r(c.x - 0.75, c.y, 1.5, c.h), 0.0, white);
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, w: f32) -> Option<Why> {
        let (t, s) = (*ui.t, ui.s);
        s.fill(r(0.0, 0.0, w, BAR), 0.0, t.backdrop(t.side));
        s.fill(r(0.0, BAR - 1.0, w, 1.0), 0.0, t.line);
        let mut x = 8.0;
        let mut slot = |gap: f32| {
            let a = r(x + gap, 7.0, 34.0, 34.0);
            x += 35.0 + gap;
            a
        };
        let letters: Vec<char> = self.style.ed_keys.chars().collect();
        for (n, (tool, name, _)) in TOOLS.iter().enumerate() {
            let a = slot(if matches!(tool, Pen | Arrow | Text | Eraser) { 9.0 } else { 0.0 });
            let tip = format!("{name} ({})", letters.get(n).unwrap_or(&' '));
            if ui.tool(name, &tip, self.tool == *tool, true, a, |s, a, c| sketch(s, *tool, a, c)) {
                self.pick(*tool);
            }
        }
        let icon = |g: char| move |s: &Surface, a: R, c: Rgba| s.icon(g, a, 15.0, c);
        let (undo, redo) = (!self.past.is_empty() || self.before.is_some(), !self.next.is_empty());
        if ui.tool("undo", "Undo (Ctrl+Z)", false, undo, slot(9.0), icon(glyph::UNDO)) {
            self.step(true);
        }
        if ui.tool("redo", "Redo (Ctrl+Y)", false, redo, slot(0.0), icon(glyph::REDO)) {
            self.step(false);
        }
        // Turning redraws the whole picture, which can't happen in the middle of a frame.
        for (how, tip, g, gap) in [
            (Turn::Right, "Turn right", glyph::TURN, 9.0),
            (Turn::Across, "Flip left to right", glyph::ACROSS, 0.0),
            (Turn::Down, "Flip upside down", glyph::UPDOWN, 0.0),
        ] {
            if ui.tool(tip, tip, false, true, slot(gap), icon(g)) {
                self.pending = Some(how);
            }
        }
        let mut out = None;
        let uploads = config::get().uploads;
        if ui.button("done", "Done", r(w - 80.0, 8.0, 72.0, 32.0), Kind::Primary) {
            out = Some(Why::Done);
        }
        if uploads && ui.button("upload", "Upload", r(w - 162.0, 8.0, 76.0, 32.0), Kind::Normal) {
            out = Some(Why::Upload);
        }
        let x = w - if uploads { 200.0 } else { 118.0 };
        if ui.tool("save", "Save as (Ctrl+S)", false, true, r(x, 7.0, 34.0, 34.0), icon(glyph::SAVE)) {
            out = Some(Why::Save);
        }
        let g = if self.copied { glyph::CHECK } else { glyph::COPY };
        let k = ui.m.fresh(hash("copied"), g as u64, 0.16);
        if ui.tool("copy", "Copy (Ctrl+C)", false, true, r(x - 35.0, 7.0, 34.0, 34.0), |s, a, c| s.icon(g, a, 15.0 * (0.55 + 0.45 * k), c.fade(k))) {
            out = Some(Why::Copy);
        }
        out
    }

    /// Options of the current tool, floating over the picture. Returns the space it takes.
    fn pill(&mut self, ui: &mut Ui, view: R) -> R {
        let kind = self.sel.map_or(self.tool, |i| self.doc.marks[i].tool);
        let has = !matches!(kind, Move | Eraser);
        let seen = ui.m.ramp(hash("pill"), has as u8 as f32, motion::POPOVER);
        if seen == 0.0 {
            return R::default();
        }
        if has {
            self.had = (kind, self.crop.unwrap_or(self.had.1));
        }
        // On its way out it can't be used any more.
        let blocked = ui.blocked;
        ui.blocked |= !has;
        let sheet = ui.sheet(view, motion::ease(seen));
        let a = self.options(ui, view, self.had.0, 10.0 * (1.0 - motion::ease(seen)));
        if sheet {
            ui.s.unveil();
        }
        ui.blocked = blocked;
        if has { a } else { R::default() }
    }
    fn options(&mut self, ui: &mut Ui, view: R, kind: Tool, down: f32) -> R {
        let (t, s) = (*ui.t, ui.s);
        let blur = kind == Blur;
        let cover = blur && self.style.ed_blur == BlurStyle::Solid;
        let switch = matches!(kind, Box | Ellipse | Text);
        let wide = match kind {
            Crop => 300.0,
            Blur if cover => 12.0 + 124.0 + 283.0,
            Blur => 12.0 + 124.0 + 176.0,
            _ => 12.0 + 283.0 + 172.0 + if switch { 126.0 } else { 0.0 },
        };
        // Another tool: it gets wider or narrower, and the new options come in.
        let new = ui.m.fresh(hash("options"), (kind as u64) << 1 | cover as u64, motion::CONTENT_IN);
        let wide = ui.m.ease(hash("wide"), wide, 140.0);
        let a = r((view.mid().0 - wide / 2.0).round(), view.bottom() - PILL + 4.0 + down, wide, 44.0);
        for n in 1..=5 {
            let d = n as f32 * 1.6;
            s.fill(r(a.x - d, a.y - d + 3.0, a.w + 2.0 * d, a.h + 2.0 * d), t.rad(9.0, 18.0) + d, Rgba(0.0, 0.0, 0.0, 0.035));
        }
        s.fill(a, t.rad(9.0, 18.0), t.pick(t.bg, |x| x.solid));
        s.stroke(a, t.rad(9.0, 18.0), t.edge, 1.0);
        s.clip(a);
        let sheet = ui.sheet(a, new);
        self.controls(ui, a, kind);
        if sheet {
            s.unveil();
        }
        s.unclip();
        a
    }
    fn controls(&mut self, ui: &mut Ui, a: R, kind: Tool) {
        let (t, s) = (*ui.t, ui.s);
        let inked = matches!(kind, Pen | Marker | Arrow | Line | Box | Ellipse | Text | Step);
        let blur = kind == Blur;
        let cover = blur && self.style.ed_blur == BlurStyle::Solid;
        let switch = matches!(kind, Box | Ellipse | Text);
        let (mut x, y) = (a.x + 8.0, a.y + 6.0);
        if kind == Crop {
            let c = self.had.1;
            s.text(&format!("{:.0} \u{D7} {:.0} px", c.w, c.h), r(x + 8.0, a.y, 124.0, a.h), BODY, t.text);
            if ui.button("nocrop", "Cancel", r(a.right() - 158.0, y, 74.0, 32.0), Kind::Normal) {
                self.pick(Move);
            }
            if ui.button("crop", "Crop", r(a.right() - 78.0, y, 72.0, 32.0), Kind::Primary) {
                self.apply_crop();
            }
            return;
        }
        if blur {
            let mut n = self.style.ed_blur.index();
            if ui.dropdown("blurstyle", &BlurStyle::labels(), &mut n, r(x - 2.0, y, 116.0, 32.0)) {
                self.style.ed_blur = BlurStyle::ITEMS[n].0;
                let v = (self.style.ed_blur, self.style.ed_cell);
                self.restyle(Some(s), |m| m.blur = v);
            }
            x += 124.0;
            if !cover {
                let mut v = self.style.ed_cell;
                if ui.slider("cell", &mut v, 8.0, 60.0, 2.0, &format!("{:.0} px", self.style.ed_cell), r(x - 14.0, y, 180.0, 32.0)) {
                    self.style.ed_cell = v;
                    let v = (self.style.ed_blur, v);
                    self.restyle(Some(s), |m| m.blur = v);
                }
            }
        }
        if inked || cover {
            for (c, name) in COLORS.into_iter().chain([(self.style.ed_custom, "Your own colour")]) {
                let b = r(x, y, 27.0, 32.0);
                let id = hash(name);
                let p = ui.act(id, b);
                let k = ui.m.ease(id ^ 3, (self.style.ed_color == c) as u8 as f32, 120.0);
                let (cx, cy) = b.mid();
                let rad = 8.5 + p.hover as u8 as f32;
                s.circle(cx, cy, rad, Rgba::hex(c));
                s.stroke(r(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, t.text.alpha(0.28), 1.0);
                if k > 0.01 {
                    s.stroke(r(cx - 12.5, cy - 12.5, 25.0, 25.0), 12.5, t.text.fade(k), 2.0);
                }
                ui.ring(id, r(cx - 10.0, cy - 10.0, 20.0, 20.0), 10.0);
                ui.tip(name, name, b, p.hover);
                if p.clicked {
                    self.recolor(Some(s), c);
                }
                x += 27.0;
            }
            let pick = |s: &Surface, a: R, c: Rgba| s.icon(glyph::DROPPER, a, 14.0, c);
            if ui.tool("dropper", "Pick a colour from the picture", self.dropper, true, r(x + 2.0, y + 1.0, 30.0, 30.0), pick) {
                self.dropper = !self.dropper;
            }
            x += 40.0;
        }
        if inked {
            let mut v = self.style.ed_size;
            if ui.slider("size", &mut v, 1.0, 40.0, 1.0, &format!("{:.0} px", self.style.ed_size), r(x - 18.0, y, 180.0, 32.0)) {
                self.style.ed_size = v;
                self.restyle(Some(s), |m| m.size = v);
            }
            x += 172.0;
        }
        if switch {
            let text = kind == Text;
            let mut on = if text { self.style.ed_label } else { self.style.ed_fill };
            s.text(if text { "Background" } else { "Fill" }, r(x - 8.0, a.y, 70.0, a.h), CAPTION.right(), t.text2);
            if ui.toggle("fill", &mut on, r(x + 66.0, a.y, 46.0, a.h)) {
                if text {
                    self.style.ed_label = on;
                    self.restyle(Some(s), |m| m.label = on);
                } else {
                    self.style.ed_fill = on;
                    self.restyle(Some(s), |m| m.fill = on);
                }
            }
        }
    }
}

fn t_speed(t: &Theme) -> f32 {
    t.sm.map_or(1.0, |x| x.speed)
}

/// Toolbar pictures. The shapes are drawn rather than taken from the icon font, so they show
/// exactly what each tool makes.
fn sketch(s: &Surface, tool: Tool, a: R, c: Rgba) {
    let (x, y) = a.mid();
    match tool {
        Move => {
            let p = [(-4.5, -7.0), (-4.5, 5.5), (-1.4, 2.6), (0.8, 7.2), (3.0, 6.2), (0.9, 1.8), (5.2, 1.5), (-4.5, -7.0)];
            s.path(&p.map(|p| (x + p.0, y + p.1)), 1.3, c, false);
        }
        Arrow => {
            s.path(&[(x - 6.0, y + 6.0), (x + 6.0, y - 6.0)], 1.4, c, false);
            s.path(&[(x - 1.0, y - 6.0), (x + 6.0, y - 6.0), (x + 6.0, y + 1.0)], 1.4, c, false);
        }
        Line => s.path(&[(x - 6.5, y + 6.5), (x + 6.5, y - 6.5)], 1.4, c, false),
        Box => s.stroke(r(x - 7.5, y - 6.0, 15.0, 12.0), 2.0, c, 1.3),
        Ellipse => s.ellipse(r(x - 7.0, y - 7.0, 14.0, 14.0), c, 1.3),
        Step => {
            s.ellipse(r(x - 7.5, y - 7.5, 15.0, 15.0), c, 1.3);
            s.text("1", r(x - 10.0, y - 10.5, 20.0, 20.0), ts(10.5, 600).center(), c);
        }
        Blur => {
            for (n, k) in [1.0, 0.45, 0.7, 0.45, 0.8, 0.3, 0.7, 0.3, 1.0].iter().enumerate() {
                s.fill(r(x - 7.5 + (n % 3) as f32 * 5.0, y - 7.5 + (n / 3) as f32 * 5.0, 4.4, 4.4), 0.0, c.fade(*k));
            }
        }
        _ => {
            let g = match tool {
                Crop => glyph::CROP,
                Pen => glyph::PEN,
                Marker => glyph::MARKER,
                Text => glyph::LETTER,
                _ => glyph::ERASER,
            };
            s.icon(g, a, 15.0, c);
        }
    }
}

impl View for Editor {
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
            WM_GETMINMAXINFO => {
                unsafe { (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (MIN_W * k) as i32, y: (420.0 * k) as i32 } };
                Some(LRESULT(0))
            }
            WM_SETCURSOR if l.0 & 0xFFFF == HTCLIENT as isize => {
                unsafe { SetCursor(LoadCursorW(None, self.cursor).ok()) };
                Some(LRESULT(1))
            }
            // Closing the window keeps the edits, the same as Done.
            WM_CLOSE => {
                if self.send(Why::Done) {
                    self.leave();
                    None
                } else {
                    Some(LRESULT(0))
                }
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
                (self.style.ed_keys, self.style.ed_auto) = (c.ed_keys.clone(), c.ed_auto);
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
            crate::log(&format!("editor could not draw: {e}"));
            return Next::Close;
        }
        let one = 1.0 / k;
        if !std::mem::replace(&mut self.started, true) {
            if self.style.ed_zoom == StartZoom::Actual {
                self.canvas.actual(one);
            }
            self.pick(self.tool);
        }
        let (w, ht) = (pw as f32 / k, ph as f32 / k);
        let view = r(0.0, BAR, w, ht - BAR - FOOT);
        let mut out = if self.mem.wants_escape() { None } else { self.keys(view.mid(), one) };
        if let Some(how) = self.pending.take() {
            self.turn(how);
        }
        let Some(bitmap) = self.bitmap() else { return Next::Close };
        let room = r(view.x + 16.0, view.y + 16.0, view.w - 32.0, view.h - 24.0 - PILL);
        self.canvas.still = self.theme.still;
        self.canvas.layout(room, self.doc.base.w as f32, self.doc.base.h as f32, one);
        let at = self.canvas.at;
        // Moved out so the drawing code can borrow the rest.
        let s = self.surface.take().unwrap();
        let (mut mem, mut input) = (std::mem::take(&mut self.mem), std::mem::take(&mut self.input));
        let t = self.theme;

        s.begin();
        t.cover(&s, r(0.0, 0.0, w, ht));
        s.clip(view);
        let full = at.rect(self.doc.area());
        let turned = self.spin.as_ref().map(|(how, t)| (*how, t.elapsed().as_secs_f32() * t_speed(&self.theme) / 0.3)).filter(|x| x.1 < 1.0);
        if let Some((how, k)) = turned {
            // From how it was to how it is: a quarter turn, or over its own middle.
            let e = motion::bezier((0.45, 0.0), (0.15, 1.0), k);
            let over = 2.0 * e - 1.0;
            let (degrees, side) = match how {
                Turn::Right => (-90.0 * (1.0 - e), (1.0, 1.0)),
                Turn::Across => (0.0, (over, 1.0)),
                Turn::Down => (0.0, (1.0, over)),
            };
            s.clip(view);
            s.spun(at.k, (at.x, at.y), full.mid(), degrees, side);
        } else {
            self.spin = None;
            s.fill(grown(full, 1.0), 0.0, t.text.alpha(0.16));
            s.clip(full);
            s.zoomed(at.k, at.x, at.y);
        }
        self.doc.paint(&s, &bitmap, self.style.ed_step as usize, at.k > one * 2.5);
        if let Some(d) = &self.draft {
            d.paint(&s, &self.doc.base, self.doc.steps() + self.style.ed_step as usize);
        }
        s.unzoomed();
        s.unclip();
        let what = (self.crop.is_some() as u64) << 32 | self.sel.map_or(0, |i| i as u64 + 1);
        let k = mem.fresh(hash("overlay"), what, 0.12);
        if turned.is_none() {
            if k < 1.0 {
                s.veil(view, k);
            }
            self.overlay(&s, &t);
            if k < 1.0 {
                s.unveil();
            }
        }
        s.unclip();
        let moving = turned.is_some() || k < 1.0 || self.canvas.moving;

        let mut ui = Ui::new(&s, &t, &mut mem, &mut input);
        let had = ui.taken();
        out = self.toolbar(&mut ui, w).or(out);
        let pill = self.pill(&mut ui, view);
        // Foot: size on the left, zoom on the right.
        let foot = r(0.0, ht - FOOT, w, FOOT);
        s.fill(foot, 0.0, t.backdrop(t.side));
        let info = format!("{} \u{D7} {} px", self.doc.base.w, self.doc.base.h);
        s.text(&info, r(14.0, foot.y, 160.0, FOOT), CAPTION, t.text2);
        let note = match (self.copied, self.caret.is_some()) {
            (_, true) => "Esc or a click outside finishes the text",
            (true, _) => "Copied to your clipboard",
            _ if self.style.ed_auto && self.past.is_empty() => "Changes are copied as you go",
            _ => "",
        };
        ui.label(hash("note"), note, r(w / 2.0 - 160.0, foot.y, 320.0, FOOT), CAPTION.center(), t.text2);
        let fitted = self.canvas.fitted();
        let label = format!("{:.0}%", at.k / one * 100.0);
        let tip = if fitted { "Show actual size (Ctrl+1)" } else { "Fit the window (Ctrl+0)" };
        let z = r(w - 70.0, foot.y + 2.0, 60.0, FOOT - 4.0);
        if ui.tool("zoom", tip, false, true, z, |s, a, c| s.text(&label, a, CAPTION.center(), c)) {
            if fitted { self.canvas.actual(one) } else { self.canvas.fit() }
        }
        let free = !had && !ui.taken();
        let over = free && ui.i.inside && view.has(ui.i.x, ui.i.y) && !pill.has(ui.i.x, ui.i.y);
        ui.finish();
        let drawn = s.end();
        let (busy, wake) = (mem.busy || morphing || moving, mem.wake);
        (self.mem, self.input, self.surface) = (mem, input, Some(s));
        if let Err(e) = drawn {
            crate::log(&format!("editor lost its surface: {e}"));
            (self.surface, self.bitmap) = (None, None);
            for m in self.past.iter().chain(&self.next).chain([&self.doc]).flat_map(|d| &d.marks) {
                m.cells.take();
            }
            return Next::Now;
        }

        // The picture itself. Anything that changes here shows up in the next frame.
        let active = self.drag.is_some();
        self.mouse(over);
        if self.input.released && self.caret.is_none() {
            self.commit();
        }
        let changed = active || self.drag.is_some() || self.input.pressed || self.input.released;
        if over {
            unsafe { SetCursor(LoadCursorW(None, self.cursor).ok()) };
        }
        if let Some(why) = out {
            if matches!(why, Why::Done | Why::Upload) && self.crop.is_some() {
                self.apply_crop();
            }
            if self.send(why) {
                self.copied |= why == Why::Copy;
                if matches!(why, Why::Done | Why::Upload) {
                    self.leave();
                    return Next::Close;
                }
            }
            return Next::Now;
        }
        if self.pending.is_some() || busy || changed {
            return Next::Now;
        }
        // Copy once the hand rests, so drawing never waits for it.
        const REST: Duration = Duration::from_millis(250);
        match self.dirty {
            Some(t) if self.style.ed_auto && self.caret.is_none() => {
                if t.elapsed() < REST {
                    return Next::After(REST.as_millis() as u32);
                }
                self.copied = self.send(Why::Change);
                Next::Now
            }
            _ => wake.map_or(Next::Idle, Next::After),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edges_pull_and_lines_straighten() {
        let a = r(10.0, 10.0, 80.0, 40.0);
        assert_eq!(grip(a, (11.0, 30.0), 6.0), Some((-1, 0)));
        assert_eq!(grip(a, (89.0, 51.0), 6.0), Some((1, 1)));
        assert_eq!((grip(a, (50.0, 30.0), 6.0), grip(a, (200.0, 30.0), 6.0)), (None, None));
        assert_eq!(pulled(a, (-1, 0), (0.0, 99.0)), ((0.0, 10.0), (90.0, 50.0)));
        let p = straight((0.0, 0.0), (100.0, 8.0));
        assert!(p.1.abs() < 0.01 && (p.0 - 100.0).abs() < 1.0);
    }
    #[test]
    fn tool_lists_agree() {
        assert_eq!(TOOLS.len(), config::TOOL_KEYS.len());
        assert_eq!(TOOLS.len() + 1, StartTool::ITEMS.len());
    }
}
