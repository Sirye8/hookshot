//! Global shortcuts, including the PrtSc takeover.
use crate::{
    app::main_hwnd,
    config::{Config, Hotkey},
    helper,
    sys,
};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::*,
    WindowsAndMessaging::GetForegroundWindow,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    PrtSc = 1,
    Upload,
    Dismiss,
    Pause,
    Settings,
    Snip,
    Edit,
    Text,
    Translate,
    Pin,
    Again,
}
pub const ALL: [Key; 11] = [
    Key::PrtSc, Key::Upload, Key::Dismiss, Key::Pause, Key::Settings, Key::Snip, Key::Edit, Key::Text, Key::Translate, Key::Pin, Key::Again,
];

pub fn name(k: Hotkey) -> String {
    let mut s = String::new();
    for (m, n) in [(MOD_WIN, "Win"), (MOD_CONTROL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift")] {
        if k.mods & m.0 != 0 {
            s += n;
            s += " + ";
        }
    }
    let vk = VIRTUAL_KEY(k.vk as u16);
    if vk == VK_SNAPSHOT {
        return s + "PrtSc";
    }
    unsafe {
        let mut scan = MapVirtualKeyW(k.vk, MAPVK_VK_TO_VSC) << 16;
        let extended = [
            VK_INSERT, VK_DELETE, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_DIVIDE,
        ];
        if extended.contains(&vk) {
            scan |= 1 << 24;
        }
        let mut b = [0u16; 40];
        let n = GetKeyNameTextW(scan as i32, &mut b);
        if n > 0 { s + &String::from_utf16_lossy(&b[..n as usize]) } else { s + &format!("Key {}", k.vk) }
    }
}

/// Turn a pressed key into a shortcut. `None` while only modifiers are down or it would be unsafe.
pub fn from_press(vk: u16) -> Option<Hotkey> {
    let key = VIRTUAL_KEY(vk);
    let modifiers = [
        VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LSHIFT, VK_RSHIFT, VK_LCONTROL, VK_RCONTROL, VK_LMENU, VK_RMENU,
    ];
    if modifiers.contains(&key) {
        return None;
    }
    let held = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
    let mut mods = HOT_KEY_MODIFIERS(0);
    for (k, m) in [(VK_CONTROL, MOD_CONTROL), (VK_MENU, MOD_ALT), (VK_SHIFT, MOD_SHIFT), (VK_LWIN, MOD_WIN), (VK_RWIN, MOD_WIN)] {
        if held(k) {
            mods |= m;
        }
    }
    // A plain letter as a global shortcut would stop you typing it anywhere.
    let function = (VK_F1.0..=VK_F24.0).contains(&vk) || key == VK_PAUSE || key == VK_SCROLL;
    let strong = mods.0 & (MOD_CONTROL.0 | MOD_ALT.0 | MOD_WIN.0) != 0;
    (function || strong).then_some(Hotkey { mods: mods.0, vk: vk as u32 })
}

#[derive(Default)]
pub struct Keys {
    on: [Option<Hotkey>; ALL.len()],
    /// Shortcuts another program already holds.
    pub taken: Vec<Key>,
    /// PrtSc is with Windows or our helper, because a program with more rights is in front.
    pub away: bool,
}

impl Keys {
    fn put(&mut self, k: Key, want: Option<Hotkey>) {
        let slot = &mut self.on[k as usize - 1];
        if *slot == want {
            return;
        }
        let known = self.taken.contains(&k);
        self.taken.retain(|t| *t != k);
        unsafe {
            if slot.take().is_some() {
                let _ = UnregisterHotKey(Some(main_hwnd()), k as i32);
            }
            if let Some(h) = want {
                let mods = HOT_KEY_MODIFIERS(h.mods) | MOD_NOREPEAT;
                match RegisterHotKey(Some(main_hwnd()), k as i32, mods, h.vk) {
                    Ok(()) => *slot = Some(h),
                    Err(e) => {
                        self.taken.push(k);
                        if !known {
                            crate::log(&format!("shortcut {} is taken: {e}", name(h)));
                        }
                    }
                }
            }
        }
    }
    pub fn sync(&mut self, c: &Config, paused: bool) {
        let set = |h: Hotkey| (h.vk != 0).then_some(h);
        let snap = Hotkey { mods: 0, vk: VK_SNAPSHOT.0 as u32 };
        let mut prtsc = c.prtsc && !paused && !steps_aside(c);
        self.away = prtsc && sys::outranks_us(unsafe { GetForegroundWindow() });
        prtsc &= !self.away;
        self.put(Key::PrtSc, prtsc.then_some(snap));
        helper::want(self.away);
        self.put(Key::Upload, set(c.key_upload));
        self.put(Key::Dismiss, set(c.key_dismiss));
        self.put(Key::Pause, set(c.key_pause));
        self.put(Key::Settings, set(c.key_settings));
        self.put(Key::Snip, set(c.key_snip));
        self.put(Key::Edit, set(c.key_edit));
        self.put(Key::Text, set(c.key_text));
        self.put(Key::Translate, set(c.key_translate));
        self.put(Key::Pin, set(c.key_pin));
        self.put(Key::Again, set(c.key_again));
    }
    /// Give PrtSc back to the program in front. Used when it went fullscreen after we last looked.
    pub fn pass_prtsc(&mut self, c: &Config) -> bool {
        if !steps_aside(c) {
            return false;
        }
        self.put(Key::PrtSc, None);
        let key = |up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_SNAPSHOT,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                    ..Default::default()
                },
            },
        };
        unsafe { SendInput(&[key(false), key(true)], size_of::<INPUT>() as i32) };
        true
    }
}

/// Should PrtSc be left alone for the program in front?
fn steps_aside(c: &Config) -> bool {
    let h = unsafe { GetForegroundWindow() };
    if c.prtsc_skip_fullscreen && sys::is_fullscreen(h) {
        return true;
    }
    if c.prtsc_exclude.is_empty() {
        return false;
    }
    let exe = sys::exe_of_window(h);
    c.prtsc_exclude.iter().any(|x| x.eq_ignore_ascii_case(&exe))
}
