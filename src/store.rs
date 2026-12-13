//! Where pictures are kept: the screenshot Windows saved, and Hookshot's own optional folder.
use crate::{
    config::{AfterEdit, Config, FileFormat, Sort},
    gfx, sys,
};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Snip,
    Edited,
    Uploaded,
    Translated,
}
impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Snip => "Snip",
            Kind::Edited => "Edited",
            Kind::Uploaded => "Uploaded",
            Kind::Translated => "Translated",
        }
    }
    fn folder(self) -> &'static str {
        if self == Kind::Snip { "Snips" } else { self.name() }
    }
}

pub fn folder(c: &Config) -> PathBuf {
    let own = PathBuf::from(c.folder.trim());
    if own.is_absolute() { own } else { sys::pictures_dir().join("Hookshot") }
}

/// Fill in the file name pattern. Anything Windows doesn't allow in a name is dropped.
pub fn name(pattern: &str, kind: Kind, app: &str, w: u32, h: u32) -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let app = app.strip_suffix(".exe").unwrap_or(app);
    let n = pattern
        .replace("{date}", &format!("{}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay))
        .replace("{time}", &format!("{:02}{:02}{:02}", t.wHour, t.wMinute, t.wSecond))
        .replace("{kind}", kind.name())
        .replace("{app}", app)
        .replace("{size}", &format!("{w}x{h}"));
    let n: String = n.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).take(120).collect();
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = n.trim_matches(['.', ' ']);
    // Windows keeps these names for devices.
    let first = n.split('.').next().unwrap_or("").to_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&first.as_str())
        || first.len() == 4 && (first.starts_with("COM") || first.starts_with("LPT"));
    if n.is_empty() || device { format!("{} {:02}{:02}{:02}", kind.name(), t.wHour, t.wMinute, t.wSecond) } else { n.into() }
}

/// The same name with a number when that file is already there.
fn free(dir: &Path, name: &str, ext: &str) -> PathBuf {
    (1..)
        .map(|n| dir.join(if n == 1 { format!("{name}.{ext}") } else { format!("{name} ({n}).{ext}") }))
        .find(|p| !p.exists())
        .unwrap()
}

fn write(p: &Path, data: &[u8]) -> Option<PathBuf> {
    let go = || -> std::io::Result<()> {
        std::fs::create_dir_all(p.parent().unwrap_or(Path::new("")))?;
        let tmp = p.with_extension("hookshot-tmp");
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, p).inspect_err(|_| drop(std::fs::remove_file(&tmp)))
    };
    go().inspect_err(|e| crate::log(&format!("could not save {p:?}: {e}"))).ok().map(|_| p.into())
}

/// Encode for a file with this extension. `None` when Hookshot doesn't write that kind.
fn encoded(png: &[u8], ext: &str, quality: f32) -> Option<Vec<u8>> {
    match ext {
        "png" => Some(png.to_vec()),
        "jpg" | "jpeg" => gfx::encode_jpeg(&gfx::decode(png, u32::MAX).ok()?.0, quality).ok(),
        _ => None,
    }
}

/// Save to exactly this file, which the user picked.
pub fn save_as(c: &Config, p: &Path, png: &[u8]) -> Option<PathBuf> {
    let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    match encoded(png, &ext, c.jpeg_quality) {
        Some(d) => write(p, &d),
        None => write(&p.with_extension("png"), png),
    }
}

/// Save into Hookshot's folder, if it's on and wants this kind.
pub fn keep(c: &Config, kind: Kind, data: &[u8], ext: &str, app: &str) -> Option<PathBuf> {
    let wanted = match kind {
        Kind::Snip => c.save_snips,
        Kind::Edited => c.save_edited,
        Kind::Uploaded => c.save_uploaded,
        Kind::Translated => c.save_translated,
    };
    if !c.folder_on || !wanted {
        return None;
    }
    let (w, h) = gfx::decode(data, 16).ok()?.1;
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let dir = folder(c).join(match c.sort {
        Sort::Together => String::new(),
        Sort::Kind => kind.folder().into(),
        Sort::Month => format!("{}-{:02}", t.wYear, t.wMonth),
        Sort::App if app.is_empty() => "Other".into(),
        Sort::App => name("{app}", kind, app, w, h),
    });
    let name = name(&c.file_name, kind, app, w, h);
    // One at a time, or two pictures could end up with the same free name.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap();
    // Photos and animations dropped on Hookshot keep their own format.
    let (data, ext) = match (ext, c.file_format) {
        ("png", FileFormat::Jpeg) => (encoded(data, "jpg", c.jpeg_quality)?, "jpg"),
        _ => (data.to_vec(), ext),
    };
    write(&free(&dir, &name, ext), &data)
}

/// Do what the settings say with the screenshot file itself. Returns the file that now holds the edit.
pub fn after_edit(c: &Config, original: Option<&Path>, png: &[u8]) -> Option<PathBuf> {
    let original = original.filter(|p| p.exists() && !sys::is_temp(p))?;
    let ext = original.extension()?.to_string_lossy().to_lowercase();
    match c.after_edit {
        AfterEdit::Keep => None,
        AfterEdit::Copy => {
            let stem = original.file_stem()?.to_string_lossy();
            write(&free(original.parent()?, &format!("{stem} (edited)"), "png"), png)
        }
        AfterEdit::Replace => {
            let data = encoded(png, &ext, c.jpeg_quality)?;
            // Without its copy in the Recycle Bin the original would be gone for good, so then leave it alone.
            if c.backup && !sys::recycle(original) {
                return None;
            }
            write(original, &data)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_names_are_safe() {
        assert_eq!(name("{app} {size} a/b:c?", Kind::Snip, "Code.exe", 3, 4), "Code 3x4 abc");
        assert_eq!(name("{kind}..", Kind::Edited, "", 1, 1), "Edited");
        for bad in ["", "..", "con", "LPT1.x", "///"] {
            assert!(name(bad, Kind::Snip, "", 1, 1).starts_with("Snip "), "{bad}");
        }
        assert!(!name("..\\..\\{app}", Kind::Snip, "..\\x", 1, 1).contains('\\'));
    }
    #[test]
    fn edits_go_where_the_settings_say() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let dir = std::env::temp_dir().join(format!("hookshot-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let px = |v| gfx::encode_png(&gfx::Pixels { w: 2, h: 2, data: [v, v, v, 255].repeat(4) }).unwrap();
        let (old, new, file) = (px(0), px(200), dir.join("Shot.png"));
        std::fs::write(&file, &old).unwrap();
        let mut c = Config { backup: false, ..Default::default() };
        assert!(after_edit(&c, Some(&file), &new).is_none());
        c.after_edit = AfterEdit::Copy;
        assert_eq!(after_edit(&c, Some(&file), &new).unwrap(), dir.join("Shot (edited).png"));
        assert_eq!(after_edit(&c, Some(&file), &new).unwrap(), dir.join("Shot (edited) (2).png"));
        assert_eq!(std::fs::read(&file).unwrap(), old);
        c.after_edit = AfterEdit::Replace;
        after_edit(&c, Some(&file), &new).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), new);
        (c.folder_on, c.folder, c.file_format) = (true, dir.join("Own").to_string_lossy().into(), FileFormat::Jpeg);
        assert!(keep(&c, Kind::Snip, &new, "png", "").is_none());
        let p = keep(&c, Kind::Edited, &new, "png", "").unwrap();
        assert!(p.starts_with(dir.join("Own").join("Edited")) && p.extension().unwrap() == "jpg");
        let (back, _) = gfx::decode(&std::fs::read(p).unwrap(), 9).unwrap();
        assert!(back.data[0].abs_diff(200) < 4);
        let _ = std::fs::remove_dir_all(dir);
    }
}
