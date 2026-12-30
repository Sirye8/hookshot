//! Reading snips from the clipboard and putting images, files and links back on it.
use crate::{app::main_hwnd, gfx, gfx::Pixels, sys};
use std::path::Path;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::{BITMAP, GetObjectW, HGDIOBJ},
    System::{DataExchange::*, Memory::*, Ole::*},
    UI::{Shell::DROPFILES, WindowsAndMessaging::*},
};
use windows::core::*;

/// Clipboard access that always closes again.
struct Open;
impl Open {
    /// For writing: whoever has the clipboard now gets up to a second to finish.
    fn new() -> Option<Open> {
        Open::within(100)
    }
    fn within(tries: u32) -> Option<Open> {
        // Another program may hold the clipboard for a moment.
        for _ in 0..tries {
            if unsafe { OpenClipboard(Some(main_hwnd())) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn format(name: PCWSTR) -> u32 {
    unsafe { RegisterClipboardFormatW(name) }
}
fn read(fmt: u32) -> Option<Vec<u8>> {
    unsafe {
        let h = HGLOBAL(GetClipboardData(fmt).ok()?.0);
        let p = GlobalLock(h) as *const u8;
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p, GlobalSize(h)).to_vec();
        let _ = GlobalUnlock(h);
        Some(v)
    }
}
fn write(fmt: u32, data: &[u8]) -> Result<()> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1))?;
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(h));
            return Err(E_OUTOFMEMORY.into());
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        let _ = GlobalUnlock(h);
        // On success the clipboard owns the memory.
        if let Err(e) = SetClipboardData(fmt, Some(HANDLE(h.0))) {
            let _ = GlobalFree(Some(h));
            return Err(e);
        }
        Ok(())
    }
}

pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Programs that put snips on the clipboard.
pub fn is_snipping_tool(exe: &str) -> bool {
    ["SnippingTool.exe", "ScreenClippingHost.exe"].iter().any(|n| exe.eq_ignore_ascii_case(n))
}

/// What just landed on the clipboard.
pub struct Landed {
    pub owner: String,
    /// The program in front, i.e. what was most likely captured.
    pub front: String,
    pub has_image: bool,
    /// Snipping Tool's own window is in front, not the dimmed screen you select on.
    pub editing: bool,
}
pub fn landed() -> Landed {
    unsafe {
        let has_image = IsClipboardFormatAvailable(format(w!("PNG"))).is_ok()
            || IsClipboardFormatAvailable(CF_DIB.0 as u32).is_ok()
            || IsClipboardFormatAvailable(CF_BITMAP.0 as u32).is_ok();
        let front = GetForegroundWindow();
        let exe = sys::exe_of_window(front);
        Landed {
            editing: is_snipping_tool(&exe) && !sys::covers_screen(front),
            owner: GetClipboardOwner().map(sys::exe_of_window).unwrap_or_default(),
            front: exe,
            has_image,
        }
    }
}

/// Is the picture on the clipboard as big as all screens together, like the one PrtSc makes?
pub fn is_whole_desktop() -> bool {
    unsafe {
        let Some(_c) = Open::new() else { return false };
        let Ok(b) = GetClipboardData(CF_BITMAP.0 as u32) else { return false };
        let mut i = BITMAP::default();
        GetObjectW(HGDIOBJ(b.0), size_of::<BITMAP>() as i32, Some(&mut i as *mut _ as _)) != 0
            && i.bmWidth == GetSystemMetrics(SM_CXVIRTUALSCREEN)
            && i.bmHeight == GetSystemMetrics(SM_CYVIRTUALSCREEN)
    }
}

/// Is another program using the clipboard right now? Only looks, so it can't get in anyone's way.
pub fn busy() -> bool {
    unsafe { GetOpenClipboardWindow() }.is_ok()
}

/// The clipboard image as PNG. Uses the original bytes when there are any.
pub fn get_image() -> Option<Vec<u8>> {
    image_in(Open::new()?)
}
fn image_in(open: Open) -> Option<Vec<u8>> {
    if let Some(png) = read(format(w!("PNG"))).filter(|p| p.starts_with(b"\x89PNG")) {
        return Some(png);
    }
    let raw = read(CF_DIB.0 as u32)?;
    drop(open);
    dib_to_png(&raw)
}

/// Our own copy of a picture that just landed, read on a thread of its own.
///
/// Snipping Tool only turns a snip into a PNG when somebody asks for it. With a big, detailed one that
/// takes most of a second, and the clipboard is locked all that time for whoever asked first. So wait
/// for our turn, for as long as `go_on` says. `None` if it said no, or if there is no picture any more.
/// Comes with the state the clipboard had then.
pub fn wait_for_image(go_on: impl Fn() -> bool) -> Option<(Vec<u8>, u32)> {
    unsafe {
        // Windows lets everyone in who names the same window, so this thread needs one of its own.
        let h = CreateWindowExW(Default::default(), w!("STATIC"), None, Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).ok()?;
        let mut got = None;
        while go_on() {
            if !busy() && OpenClipboard(Some(h)).is_ok() {
                got = image_in(Open).map(|png| (png, sequence()));
                if got.is_some() || IsClipboardFormatAvailable(CF_DIB.0 as u32).is_err() {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let _ = DestroyWindow(h);
        got
    }
}

/// Wrap a DIB in a BMP header so the normal decoder can read it.
fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |o: usize| dib.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let (header, bits) = (u32_at(0)?, u32::from(u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?)));
    let (compression, used) = (u32_at(16)?, u32_at(32)?);
    let colors = if bits <= 8 { if used == 0 { 1 << bits } else { used.min(256) } } else { 0 };
    let masks = if header == 40 && compression == 3 { 12 } else { 0 };
    let offset = 14u32.checked_add(header)?.checked_add(masks)?.checked_add(colors * 4)?;
    let mut bmp = Vec::with_capacity(dib.len() + 14);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(dib.len() as u32 + 14).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&offset.to_le_bytes());
    bmp.extend_from_slice(dib);
    let (mut px, _) = gfx::decode(&bmp, u32::MAX).ok()?;
    if px.data.chunks_exact(4).all(|p| p[3] == 0) {
        px.data.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    }
    gfx::encode_png(&px).ok()
}

/// A bottom-up 32-bit DIB, which every Windows program understands.
fn pixels_to_dib(p: &Pixels) -> Vec<u8> {
    let stride = p.w as usize * 4;
    let mut v = Vec::with_capacity(40 + p.data.len());
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&(p.w as i32).to_le_bytes());
    v.extend_from_slice(&(p.h as i32).to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&(p.data.len() as u32).to_le_bytes());
    v.extend_from_slice(&[0; 16]);
    for row in p.data.chunks_exact(stride).rev() {
        v.extend_from_slice(row);
    }
    v
}

fn drop_files(path: &Path) -> Vec<u8> {
    let head = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: true.into(), ..Default::default() };
    let mut v = unsafe {
        std::slice::from_raw_parts(&head as *const _ as *const u8, size_of::<DROPFILES>()).to_vec()
    };
    use std::os::windows::ffi::OsStrExt;
    for c in path.as_os_str().encode_wide().chain([0, 0]) {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v
}

/// Put a snip on the clipboard so it pastes as a picture in chats and editors, as a file in
/// folders, and as `text` where only text fits.
pub fn set_snip(png: &[u8], file: Option<&Path>, text: Option<&str>) -> bool {
    // Decode before opening: other programs wait while the clipboard is open.
    let dib = gfx::decode(png, u32::MAX).ok().map(|(p, _)| pixels_to_dib(&p));
    let Some(_c) = Open::new() else { return false };
    let put = || -> Result<()> {
        unsafe { EmptyClipboard()? };
        if let Some(t) = text {
            write_text(t)?;
        }
        write(format(w!("PNG")), png)?;
        if let Some(d) = &dib {
            write(CF_DIB.0 as u32, d)?;
        }
        if let Some(f) = file {
            write(CF_HDROP.0 as u32, &drop_files(f))?;
            write(format(w!("Preferred DropEffect")), &DROPEFFECT_COPY.0.to_le_bytes())?;
        }
        // Windows already kept the original in Win+V; don't list it twice.
        write(format(w!("CanIncludeInClipboardHistory")), &0u32.to_le_bytes())?;
        write(format(w!("CanUploadToCloudClipboard")), &0u32.to_le_bytes())
    };
    match put() {
        Ok(()) => true,
        Err(e) => {
            crate::log(&format!("could not write the snip to the clipboard: {e}"));
            false
        }
    }
}

fn write_text(t: &str) -> Result<()> {
    let wide: Vec<u8> = t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    write(CF_UNICODETEXT.0 as u32, &wide)
}
pub fn set_text(t: &str) -> bool {
    let Some(_c) = Open::new() else { return false };
    let done = unsafe { EmptyClipboard() }.and_then(|_| write_text(t));
    done.inspect_err(|e| crate::log(&format!("could not copy text: {e}"))).is_ok()
}
pub fn get_text() -> Option<String> {
    let _c = Open::new()?;
    let wide: Vec<u16> = read(CF_UNICODETEXT.0 as u32)?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    Some(String::from_utf16_lossy(wide.split(|&c| c == 0).next().unwrap_or(&[])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::*;
    #[test]
    fn dib_round_trip_keeps_rows_the_right_way_up() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let p = Pixels { w: 1, h: 2, data: vec![255, 0, 0, 255, 0, 0, 255, 255] };
        let png = dib_to_png(&pixels_to_dib(&p)).unwrap();
        assert_eq!(gfx::decode(&png, 9).unwrap().0.data, p.data);
        assert!(dib_to_png(&[1, 2, 3]).is_none());
    }
    #[test]
    fn drop_list_ends_with_two_nulls() {
        let v = drop_files(Path::new("C:\\a.png"));
        assert_eq!(v.len(), size_of::<DROPFILES>() + (8 + 2) * 2);
        assert!(v.ends_with(&[b'g', 0, 0, 0, 0, 0]));
    }
}
