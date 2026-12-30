//! Borderless and framed windows that draw themselves, sharing one window procedure.
use crate::{
    config::{Corners, Material, SmGlass},
    theme::Theme,
    ui::Input,
};
use std::{cell::RefCell, rc::Rc};
use windows::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows::core::*;

/// What a window wants after drawing a frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Next {
    Idle,
    Now,
    After(u32),
    Close,
}

pub trait View {
    fn input(&mut self) -> &mut Input;
    fn frame(&mut self, h: HWND) -> Next;
    /// Factor between drawing units and pixels.
    fn scale(&self, h: HWND) -> f32 {
        dpi(h)
    }
    fn message(&mut self, _h: HWND, _m: u32, _w: WPARAM, _l: LPARAM) -> Option<LRESULT> {
        None
    }
    fn recording(&self) -> bool {
        false
    }
}
type Shared = Rc<RefCell<dyn View>>;

pub fn dpi(h: HWND) -> f32 {
    unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.0
}
pub fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None) }.map(Into::into).unwrap_or_default()
}

thread_local!(static COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
/// How many windows are open right now.
pub fn count() -> usize {
    COUNT.with(|c| c.get())
}
/// The look changed; every window that cares picks it up.
pub const RETHEME: u32 = WM_APP + 9;
pub fn tell_all(m: u32) {
    unsafe extern "system" fn each(h: HWND, m: LPARAM) -> BOOL {
        unsafe {
            if GetWindowLongPtrW(h, GWLP_USERDATA) != 0 {
                let _ = PostMessageW(Some(h), m.0 as u32, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    unsafe {
        let me = windows::Win32::System::Threading::GetCurrentThreadId();
        let _ = EnumThreadWindows(me, Some(each), LPARAM(m as isize));
    }
}

pub fn create(view: Shared, title: PCWSTR, ex: WINDOW_EX_STYLE, style: WINDOW_STYLE, at: RECT) -> Result<HWND> {
    const CLASS: PCWSTR = w!("HookshotWindow");
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let c = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance(),
            lpszClassName: CLASS,
            hIcon: LoadIconW(Some(instance()), PCWSTR(1 as _)).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            style: CS_DBLCLKS,
            ..Default::default()
        };
        RegisterClassW(&c);
    });
    unsafe {
        let raw = Box::into_raw(Box::new(view));
        let r = CreateWindowExW(
            ex | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            title,
            style,
            at.left,
            at.top,
            at.right - at.left,
            at.bottom - at.top,
            None,
            None,
            Some(instance()),
            None,
        );
        match r {
            Ok(h) => {
                COUNT.with(|c| c.set(c.get() + 1));
                SetWindowLongPtrW(h, GWLP_USERDATA, raw as isize);
                Ok(h)
            }
            Err(e) => {
                drop(Box::from_raw(raw));
                Err(e)
            }
        }
    }
}

/// Apply blur, corner shape and frame colours.
pub fn dress(h: HWND, t: &Theme, corners: Corners, popup: bool) {
    fn set<T>(h: HWND, a: DWMWINDOWATTRIBUTE, v: T) {
        unsafe {
            let _ = DwmSetWindowAttribute(h, a, &v as *const T as _, size_of::<T>() as u32);
        }
    }
    let bgr = |c: crate::gfx::Rgba| {
        let v = c.to_hex();
        ((v & 0xFF) << 16) | (v & 0xFF00) | (v >> 16)
    };
    set(h, DWMWA_USE_IMMERSIVE_DARK_MODE, BOOL::from(t.dark));
    if popup && let Some(x) = &t.sm {
        // Glass, shape, edge and shadow are all ours here.
        set(h, DWMWA_USE_HOSTBACKDROPBRUSH, BOOL::from(x.glass == SmGlass::Live));
        set(h, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE);
        set(h, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
        const NONE: u32 = 0xFFFF_FFFE;
        set(h, DWMWA_BORDER_COLOR, NONE);
        unsafe {
            let _ = DwmExtendFrameIntoClientArea(h, &MARGINS::default());
        }
        return;
    }
    set(h, DWMWA_SYSTEMBACKDROP_TYPE, match t.material {
        Material::Solid => DWMSBT_NONE,
        Material::Mica => DWMSBT_MAINWINDOW,
        Material::Acrylic => DWMSBT_TRANSIENTWINDOW,
    });
    if popup {
        set(h, DWMWA_WINDOW_CORNER_PREFERENCE, match corners {
            Corners::Round => DWMWCP_ROUND,
            Corners::Small => DWMWCP_ROUNDSMALL,
            Corners::Square => DWMWCP_DONOTROUND,
        });
        set(h, DWMWA_BORDER_COLOR, bgr(t.bg.mix(t.text, if t.oled { 0.2 } else { 0.16 })));
    } else {
        const DEFAULT: u32 = 0xFFFF_FFFF;
        let solid = t.material == Material::Solid;
        // A light title bar goes grey over a dark wallpaper, so keep that one solid.
        set(h, DWMWA_CAPTION_COLOR, if solid || !t.dark { bgr(t.side) } else { DEFAULT });
        set(h, DWMWA_TEXT_COLOR, bgr(t.text));
    }
    let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(h, &m);
    }
}

/// Paint every other window of this thread that is waiting for it.
pub fn paint_others(but: HWND) {
    unsafe extern "system" fn each(h: HWND, but: LPARAM) -> BOOL {
        unsafe {
            if h.0 as isize != but.0 && GetUpdateRect(h, None, false).as_bool() {
                let _ = UpdateWindow(h);
            }
        }
        TRUE
    }
    unsafe {
        let _ = EnumThreadWindows(windows::Win32::System::Threading::GetCurrentThreadId(), Some(each), LPARAM(but.0 as isize));
    }
}
pub fn redraw(h: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(h), None, false);
    }
}

fn draw(h: HWND, v: &Shared) {
    let Ok(mut b) = v.try_borrow_mut() else { return };
    let next = b.frame(h);
    b.input().end_frame();
    drop(b);
    unsafe {
        match next {
            Next::Idle => {
                let _ = KillTimer(Some(h), 1);
            }
            Next::Now => redraw(h),
            Next::After(ms) => {
                SetTimer(Some(h), 1, ms, None);
            }
            Next::Close => {
                let _ = DestroyWindow(h);
            }
        }
    }
}

extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Shared;
        if p.is_null() {
            return DefWindowProcW(h, m, w, l);
        }
        // Hold our own reference: a handler may destroy the window.
        let v: Shared = (*p).clone();
        if m == WM_NCDESTROY {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            COUNT.with(|c| c.set(c.get() - 1));
            drop(Box::from_raw(p));
            return DefWindowProcW(h, m, w, l);
        }
        // Messages sent while a frame runs (moving, resizing) get the default treatment.
        let Ok(mut b) = v.try_borrow_mut() else { return DefWindowProcW(h, m, w, l) };
        if let Some(r) = b.message(h, m, w, l) {
            return r;
        }
        let pos = |b: &mut dyn View| {
            let k = b.scale(h);
            let i = b.input();
            (i.x, i.y) = ((l.0 as i16) as f32 / k, ((l.0 >> 16) as i16) as f32 / k);
        };
        let held = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
        match m {
            WM_PAINT => {
                let _ = ValidateRect(Some(h), None);
                drop(b);
                draw(h, &v);
                LRESULT(0)
            }
            WM_TIMER if w.0 == 1 => {
                let _ = KillTimer(Some(h), 1);
                redraw(h);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            // Keep the blur when the window isn't active.
            WM_NCACTIVATE => {
                drop(b);
                DefWindowProcW(h, m, WPARAM(1), l)
            }
            WM_MOUSEMOVE => {
                pos(&mut *b);
                if !b.input().inside {
                    b.input().inside = true;
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: h,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut t);
                }
                redraw(h);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                b.input().inside = false;
                redraw(h);
                LRESULT(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => {
                pos(&mut *b);
                let up = m == WM_LBUTTONUP;
                let i = b.input();
                if up {
                    i.released = true;
                } else {
                    (i.pressed, i.inside) = (true, true);
                }
                drop(b);
                if up {
                    let _ = ReleaseCapture();
                } else {
                    SetCapture(h);
                }
                // Draw right away so a fast click is never lost between two frames.
                draw(h, &v);
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                b.input().wheel += ((w.0 >> 16) as i16) as f32 / 120.0;
                redraw(h);
                LRESULT(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if b.recording() {
                    let k = VIRTUAL_KEY(w.0 as u16);
                    let hit = if k == VK_ESCAPE {
                        Some(Default::default())
                    } else {
                        crate::hotkeys::from_press(w.0 as u16)
                    };
                    b.input().hotkey = hit;
                } else if m == WM_SYSKEYDOWN {
                    drop(b);
                    return DefWindowProcW(h, m, w, l);
                } else {
                    b.input().keys.push((w.0 as u16, held(VK_CONTROL), held(VK_SHIFT)));
                }
                drop(b);
                draw(h, &v);
                LRESULT(0)
            }
            WM_CHAR => {
                if !b.recording() {
                    let (i, v) = (b.input(), w.0 as u32);
                    let full = if (0xDC00..0xE000).contains(&v) { 0x10000 + ((i.half & 0x3FF) << 10) + (v & 0x3FF) } else { v };
                    i.half = v;
                    i.chars.extend(char::from_u32(full));
                }
                redraw(h);
                LRESULT(0)
            }
            WM_SIZE | WM_DWMCOMPOSITIONCHANGED => {
                redraw(h);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let to = *(l.0 as *const RECT);
                drop(b);
                let (cw, ch) = (to.right - to.left, to.bottom - to.top);
                let _ = SetWindowPos(h, None, to.left, to.top, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE);
                redraw(h);
                LRESULT(0)
            }
            _ => {
                drop(b);
                DefWindowProcW(h, m, w, l)
            }
        }
    }
}

pub fn client_px(h: HWND) -> (u32, u32) {
    let mut c = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut c);
    }
    (c.right.max(1) as u32, c.bottom.max(1) as u32)
}
pub fn monitor_info(m: HMONITOR) -> (MONITORINFO, f32) {
    let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut x, mut y) = (96, 96);
    unsafe {
        let _ = GetMonitorInfoW(m, &mut i);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    (i, x as f32 / 96.0)
}
pub fn cursor() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}
pub fn animations_on() -> bool {
    let mut on = BOOL(1);
    unsafe {
        let f = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), f);
    }
    on.as_bool()
}
