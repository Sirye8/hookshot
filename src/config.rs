//! User settings: plain JSON in %APPDATA%\Hookshot\settings.json.
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

/// An enum shown as a list of labelled options in the settings window.
pub trait Choice: Copy + PartialEq + 'static {
    const ITEMS: &'static [(Self, &'static str)];
    fn index(self) -> usize {
        Self::ITEMS.iter().position(|(v, _)| *v == self).unwrap_or(0)
    }
    fn labels() -> Vec<String> {
        Self::ITEMS.iter().map(|(_, l)| l.to_string()).collect()
    }
}

macro_rules! choice {
    ($name:ident { $first:ident = $fl:literal $(, $v:ident = $l:literal)* $(,)? }) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
        pub enum $name { #[default] $first $(, $v)* }
        impl Choice for $name {
            const ITEMS: &'static [(Self, &'static str)] = &[($name::$first, $fl) $(, ($name::$v, $l))*];
        }
    };
}

choice!(ThemeId { System = "Follow Windows", Light = "Light", Dark = "Dark", Oled = "OLED black",
    Midnight = "Midnight", Forest = "Forest", Plum = "Plum", Catppuccin = "Catppuccin", Sand = "Sand" });
choice!(AccentMode { Windows = "Windows", Theme = "Theme", Snip = "Match the snip", Custom = "Custom" });
choice!(Material { Acrylic = "Acrylic blur", Mica = "Mica", Solid = "Solid" });
choice!(Corners { Round = "Round", Small = "Slight", Square = "Square" });
// The smooth look. Its own options, so turning it off leaves everything else as it was.
choice!(SmTheme { Windows = "Like Windows", Dark = "Dark", Light = "Light" });
choice!(SmGlass { Live = "Live", Wallpaper = "Wallpaper", Solid = "Solid" });
choice!(SmBorder { Normal = "Normal", Off = "Off", Clear = "Clearer" });
choice!(SmSaving { Windows = "Like Windows", Always = "Always", Never = "Never" });
choice!(SmAccent { Wallpaper = "Automatic", Windows = "Windows", Custom = "Custom" });
choice!(SmAnim { Windows = "Like Windows", On = "On", Off = "Off" });
choice!(SmStyle { Springy = "Springy", Calm = "Calm" });
choice!(SmSpeed { Normal = "Normal", Relaxed = "Relaxed", Snappy = "Snappy" });
choice!(Layout { Card = "Card", Compact = "Compact", Large = "Large" });
choice!(Position { BottomRight = "Bottom right", BottomCenter = "Bottom centre", BottomLeft = "Bottom left",
    TopRight = "Top right", TopCenter = "Top centre", TopLeft = "Top left", Cursor = "Next to the cursor" });
choice!(MonitorPick { Snip = "The display I snipped on", Primary = "Primary display" });
choice!(Motion { Slide = "Slide", Magnet = "Magnetic", Fade = "Fade", Off = "None" });
choice!(Edge { Near = "Nearest", Right = "Right", Bottom = "Bottom", Left = "Left", Top = "Top" });
choice!(Action { Ask = "Ask me", Upload = "Upload right away", Ignore = "Do nothing" });
choice!(LinkFormat { Plain = "Plain link", Markdown = "Markdown image", Html = "HTML image", BbCode = "BBCode image" });
choice!(AfterUpload { Link = "Link only", Both = "Link and image", Nothing = "Nothing" });
choice!(Click { View = "Open it", Edit = "Edit", Text = "Show its text", Pin = "Pin on top", Nothing = "Nothing" });
choice!(DragPicture { Out = "Drag it out", Swipe = "Swipe the popup away", Nothing = "Nothing" });
choice!(Expire { Never = "Never", M10 = "After 10 minutes", H1 = "After 1 hour", Day = "After 1 day", Week = "After 7 days",
    Month = "After 30 days", Custom = "Custom" });
choice!(Unit { Minutes = "minutes", Hours = "hours", Days = "days" });
choice!(UpFormat { Original = "As it is", Smaller = "JPEG if it's smaller", Jpeg = "Always JPEG" });
choice!(Editor { Hookshot = "Hookshot", Paint = "Paint", Default = "Default image app" });
choice!(StartTool { Last = "Last one used", Move = "Select", Crop = "Crop", Pen = "Pen", Marker = "Highlighter", Arrow = "Arrow",
    Line = "Line", Box = "Box", Ellipse = "Circle", Text = "Text", Step = "Numbered steps", Blur = "Blur", Eraser = "Eraser" });
choice!(BlurStyle { Pixels = "Pixelate", Smooth = "Blur", Solid = "Cover" });
choice!(StartZoom { Fit = "Fit the window", Actual = "Actual size" });
choice!(Wheel { Scroll = "Move the picture", Zoom = "Zoom" });
choice!(AfterEdit { Keep = "Keep the original", Copy = "Save the edited one beside it", Replace = "Replace it with the edited one" });
choice!(Sort { Together = "All together", Kind = "By kind", Month = "By month", App = "By program" });
choice!(FileFormat { Png = "PNG", Jpeg = "JPEG" });
choice!(TextAction { Preview = "Open the preview", Copy = "Copy everything right away" });
choice!(Breaks { Keep = "Keep line breaks", Join = "Join lines into paragraphs" });
choice!(Translator { Google = "Google", MyMemory = "MyMemory", DeepL = "DeepL" });
choice!(Cover { Match = "Match the picture", Theme = "Hookshot's colours" });
choice!(TrayClick { Uploads = "Open uploads", Settings = "Open settings", Snip = "Take a snip", Menu = "Show the menu" });
choice!(Often { Day = "Every day", Week = "Every week", Month = "Every month" });
choice!(Lang { En = "English", Ar = "Arabic", Bg = "Bulgarian", Zh = "Chinese (Simplified)", ZhT = "Chinese (Traditional)",
    Cs = "Czech", Da = "Danish", Nl = "Dutch", Et = "Estonian", Fi = "Finnish", Fr = "French", De = "German", El = "Greek",
    He = "Hebrew", Hi = "Hindi", Hu = "Hungarian", Id = "Indonesian", It = "Italian", Ja = "Japanese", Ko = "Korean",
    Lv = "Latvian", Lt = "Lithuanian", Nb = "Norwegian", Fa = "Persian", Pl = "Polish", Pt = "Portuguese",
    PtB = "Portuguese (Brazil)", Ro = "Romanian", Ru = "Russian", Sk = "Slovak", Sl = "Slovenian", Es = "Spanish",
    Sv = "Swedish", Th = "Thai", Tr = "Turkish", Uk = "Ukrainian", Ur = "Urdu", Vi = "Vietnamese" });
choice!(Service { Kappalol = "kappalol", Litterbox = "Litterbox", Tmpfiles = "tmpfiles.org", Catbox = "Catbox",
    Imgbb = "ImgBB", Custom = "Custom" });
choice!(Fallback { Off = "Just tell me", Kappalol = "Try kappalol", Litterbox = "Try Litterbox",
    Tmpfiles = "Try tmpfiles.org", Catbox = "Try Catbox", Imgbb = "Try ImgBB", Custom = "Try custom" });
choice!(LitterTime { H1 = "1 hour", H12 = "12 hours", H24 = "1 day", H72 = "3 days" });
choice!(TmpTime { M10 = "10 minutes", M30 = "30 minutes", H1 = "1 hour", H6 = "6 hours", H12 = "12 hours", H24 = "1 day", H48 = "2 days" });
choice!(ImgbbLink { Picture = "The picture", Medium = "A smaller version", Page = "Its ImgBB page" });
choice!(Shrink { Never = "Never", W2560 = "Wider than 2560 px", W1920 = "Wider than 1920 px", W1280 = "Wider than 1280 px" });

impl Fallback {
    pub fn service(self) -> Option<Service> {
        match self {
            Fallback::Off => None,
            Fallback::Kappalol => Some(Service::Kappalol),
            Fallback::Litterbox => Some(Service::Litterbox),
            Fallback::Tmpfiles => Some(Service::Tmpfiles),
            Fallback::Catbox => Some(Service::Catbox),
            Fallback::Imgbb => Some(Service::Imgbb),
            Fallback::Custom => Some(Service::Custom),
        }
    }
}
impl LitterTime {
    pub fn code(self) -> &'static str {
        match self {
            LitterTime::H1 => "1h",
            LitterTime::H12 => "12h",
            LitterTime::H24 => "24h",
            LitterTime::H72 => "72h",
        }
    }
}
impl TmpTime {
    pub fn seconds(self) -> u64 {
        match self {
            TmpTime::M10 => 600,
            TmpTime::M30 => 1800,
            TmpTime::H1 => 3600,
            TmpTime::H6 => 21_600,
            TmpTime::H12 => 43_200,
            TmpTime::H24 => 86_400,
            TmpTime::H48 => 172_800,
        }
    }
}
impl Often {
    pub fn seconds(self) -> u64 {
        match self {
            Often::Day => 86_400,
            Often::Week => 7 * 86_400,
            Often::Month => 30 * 86_400,
        }
    }
}
impl Lang {
    /// The code Google and MyMemory use. DeepL wants a few of them spelled differently.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ar => "ar",
            Lang::Bg => "bg",
            Lang::Zh => "zh-CN",
            Lang::ZhT => "zh-TW",
            Lang::Cs => "cs",
            Lang::Da => "da",
            Lang::Nl => "nl",
            Lang::Et => "et",
            Lang::Fi => "fi",
            Lang::Fr => "fr",
            Lang::De => "de",
            Lang::El => "el",
            Lang::He => "he",
            Lang::Hi => "hi",
            Lang::Hu => "hu",
            Lang::Id => "id",
            Lang::It => "it",
            Lang::Ja => "ja",
            Lang::Ko => "ko",
            Lang::Lv => "lv",
            Lang::Lt => "lt",
            Lang::Nb => "no",
            Lang::Fa => "fa",
            Lang::Pl => "pl",
            Lang::Pt => "pt-PT",
            Lang::PtB => "pt-BR",
            Lang::Ro => "ro",
            Lang::Ru => "ru",
            Lang::Sk => "sk",
            Lang::Sl => "sl",
            Lang::Es => "es",
            Lang::Sv => "sv",
            Lang::Th => "th",
            Lang::Tr => "tr",
            Lang::Uk => "uk",
            Lang::Ur => "ur",
            Lang::Vi => "vi",
        }
    }
}
impl Shrink {
    pub fn max_width(self) -> Option<u32> {
        match self {
            Shrink::Never => None,
            Shrink::W2560 => Some(2560),
            Shrink::W1920 => Some(1920),
            Shrink::W1280 => Some(1280),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

/// A key or token. Written to disk encrypted for the current Windows user, so a copied or
/// exported settings file does not give it away.
#[derive(Clone, PartialEq, Default)]
pub struct Secret(pub String);
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() { "Secret(empty)" } else { "Secret(set)" })
    }
}
impl Serialize for Secret {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::sys::protect(&self.0))
    }
}
impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Secret(crate::sys::unprotect(&String::deserialize(d)?)))
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub app: String,
    pub action: Action,
}

/// Tool letters in the editor, in the order of its toolbar.
pub const TOOL_KEYS: &str = "VCPHALRETNBX";

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    // capture
    pub min_size: f32,
    pub snips: bool,
    pub winprtsc: bool,
    pub edits: bool,
    pub paste_file: bool,
    pub popup: bool,
    pub uploads: bool,
    pub default_action: Action,
    pub rules: Vec<Rule>,
    pub prtsc: bool,
    pub prtsc_skip_fullscreen: bool,
    pub prtsc_exclude: Vec<String>,
    // popup
    pub layout: Layout,
    pub position: Position,
    pub monitor: MonitorPick,
    pub margin_x: f32,
    pub margin_y: f32,
    pub scale: f32,
    pub seconds: f32,
    pub done_seconds: f32,
    pub hover_pause: bool,
    pub countdown: bool,
    pub max_stack: u32,
    pub hide_fullscreen: bool,
    pub hide_from_capture: bool,
    pub motion: Motion,
    /// Where a magnetic popup comes out of the screen.
    pub magnet: Edge,
    pub sound: bool,
    pub sound_snip: bool,
    pub sound_done: bool,
    pub volume: f32,
    pub delay: f32,
    pub speed: f32,
    pub fail_seconds: f32,
    pub click: Click,
    pub drag: DragPicture,
    pub show_info: bool,
    pub btn_edit: bool,
    pub btn_text: bool,
    pub btn_translate: bool,
    pub btn_pin: bool,
    pub btn_folder: bool,
    pub btn_delete: bool,
    pub done_open: bool,
    pub done_image: bool,
    pub done_time: bool,
    pub done_delete: bool,
    // editor
    pub editor: Editor,
    pub ed_auto: bool,
    pub ed_offer: bool,
    pub ed_tool: StartTool,
    pub ed_last: StartTool,
    pub ed_remember: bool,
    pub ed_color: u32,
    pub ed_custom: u32,
    pub ed_size: f32,
    pub ed_smooth: bool,
    pub ed_marker: f32,
    pub ed_fill: bool,
    pub ed_label: bool,
    pub ed_step: u32,
    pub ed_blur: BlurStyle,
    pub ed_cell: f32,
    pub ed_zoom: StartZoom,
    pub ed_wheel: Wheel,
    pub ed_max: bool,
    pub ed_keys: String,
    // files
    pub after_edit: AfterEdit,
    pub backup: bool,
    pub folder_on: bool,
    pub folder: String,
    pub save_snips: bool,
    pub save_edited: bool,
    pub save_uploaded: bool,
    pub save_translated: bool,
    pub sort: Sort,
    pub file_name: String,
    pub file_format: FileFormat,
    pub jpeg_quality: f32,
    pub temp_days: f32,
    // text
    pub text_action: TextAction,
    pub text_breaks: Breaks,
    pub text_marks: bool,
    pub text_all: bool,
    pub text_on_select: bool,
    pub text_close: bool,
    pub ocr_lang: String,
    pub translator: Translator,
    pub translate_to: Lang,
    pub translate_auto: bool,
    pub deepl_key: Secret,
    pub cover: Cover,
    pub cover_size: f32,
    // look
    pub smooth: bool,
    pub sm_follow: bool,
    pub sm_theme: SmTheme,
    pub sm_glass: SmGlass,
    pub sm_tint: f32,
    pub sm_shadows: f32,
    pub sm_corners: f32,
    pub sm_border: SmBorder,
    pub sm_saving: SmSaving,
    pub sm_accent: SmAccent,
    pub sm_color: u32,
    pub sm_font: String,
    pub sm_anim: SmAnim,
    pub sm_style: SmStyle,
    pub sm_speed: SmSpeed,
    pub sm_marquee: bool,
    pub sm_album: bool,
    pub sm_magnify: bool,
    pub sm_growth: f32,
    pub sm_hop: bool,
    pub sm_edge_glow: bool,
    pub sm_flight: bool,
    pub sm_react: bool,
    pub theme: ThemeId,
    pub accent_mode: AccentMode,
    pub accent: u32,
    pub material: Material,
    pub opacity: f32,
    pub corners: Corners,
    // upload
    pub service: Service,
    pub fallback: Fallback,
    pub domain: String,
    pub litter_time: LitterTime,
    pub litter_long: bool,
    pub tmp_time: TmpTime,
    pub catbox_album: String,
    pub imgbb_link: ImgbbLink,
    pub catbox_hash: Secret,
    pub imgbb_key: Secret,
    pub custom_url: String,
    pub custom_field: String,
    pub custom_extra: String,
    pub custom_header: Secret,
    pub custom_link: String,
    pub custom_delete: String,
    pub long_links: bool,
    pub hide_name: bool,
    pub add_ext: bool,
    pub strip_exif: bool,
    pub format: LinkFormat,
    pub after: AfterUpload,
    pub shrink: Shrink,
    pub reuse: bool,
    pub open_after: bool,
    pub history: bool,
    pub history_max: u32,
    pub expire: Expire,
    pub expire_n: f32,
    pub expire_unit: Unit,
    pub check_link: bool,
    pub retries: f32,
    pub up_format: UpFormat,
    pub up_quality: f32,
    pub confirm: bool,
    pub thumbs: bool,
    // shortcuts
    pub key_snip: Hotkey,
    pub key_edit: Hotkey,
    pub key_text: Hotkey,
    pub key_translate: Hotkey,
    pub key_pin: Hotkey,
    pub key_again: Hotkey,
    pub key_upload: Hotkey,
    pub key_dismiss: Hotkey,
    pub key_pause: Hotkey,
    pub key_settings: Hotkey,
    // app
    pub autostart: bool,
    pub tray: bool,
    pub explorer_menu: bool,
    pub mute_native: bool,
    /// The notification was already off before Hookshot turned it off.
    pub was_muted: bool,
    pub tray_click: TrayClick,
    pub updates: bool,
    pub update_every: Often,
    pub welcomed: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            min_size: 0.0, snips: true, winprtsc: true, edits: true, paste_file: true, popup: true, uploads: true, default_action: Action::Ask, rules: vec![],
            prtsc: true, prtsc_skip_fullscreen: true, prtsc_exclude: vec![],
            layout: Layout::Card, position: Position::BottomRight, monitor: MonitorPick::Snip, margin_x: 16.0, margin_y: 16.0,
            scale: 1.0, seconds: 7.0, done_seconds: 4.0, hover_pause: true, countdown: true, max_stack: 3,
            hide_fullscreen: true, hide_from_capture: true, motion: Motion::Slide, magnet: Edge::Near, sound: false,
            sound_snip: true, sound_done: true, volume: 0.5, delay: 0.0, speed: 1.0, fail_seconds: 8.0, click: Click::View,
            drag: DragPicture::Out, show_info: true, btn_translate: false, done_open: true, done_image: true, done_time: true, done_delete: true,
            btn_edit: true, btn_text: true, btn_pin: true, btn_folder: false, btn_delete: false,
            editor: Editor::Hookshot, ed_auto: true, ed_offer: true, ed_tool: StartTool::Last, ed_last: StartTool::Pen,
            ed_remember: true, ed_color: 0xE5484D, ed_custom: 0x8E4EC6, ed_size: 4.0, ed_smooth: true, ed_marker: 0.4,
            ed_fill: false, ed_label: false, ed_step: 1, ed_blur: BlurStyle::Pixels, ed_cell: 14.0, ed_zoom: StartZoom::Fit,
            ed_wheel: Wheel::Scroll, ed_max: false, ed_keys: TOOL_KEYS.into(),
            after_edit: AfterEdit::Keep, backup: true, folder_on: false, folder: String::new(), save_snips: false,
            save_edited: true, save_uploaded: true, save_translated: true, sort: Sort::Kind, file_name: "{kind} {date} {time}".into(),
            file_format: FileFormat::Png, jpeg_quality: 0.9, temp_days: 1.0,
            text_action: TextAction::Preview, text_breaks: Breaks::Keep, text_marks: true, text_all: false, text_on_select: false,
            text_close: false, ocr_lang: String::new(), translator: Translator::Google, translate_to: Lang::En,
            translate_auto: false, deepl_key: Secret::default(), cover: Cover::Match, cover_size: 1.0,
            smooth: false, sm_follow: true, sm_theme: SmTheme::Windows, sm_glass: SmGlass::Live, sm_tint: 0.62, sm_shadows: 1.0,
            sm_corners: 1.0, sm_border: SmBorder::Normal, sm_saving: SmSaving::Windows, sm_accent: SmAccent::Wallpaper,
            sm_color: 0x7AA2F7, sm_font: String::new(), sm_anim: SmAnim::Windows, sm_style: SmStyle::Springy, sm_speed: SmSpeed::Normal,
            sm_marquee: true, sm_album: true, sm_magnify: true, sm_growth: 1.4, sm_hop: true, sm_edge_glow: true, sm_flight: true, sm_react: true,
            theme: ThemeId::System, accent_mode: AccentMode::Windows, accent: 0x3B82C4,
            material: Material::Acrylic, opacity: 0.72, corners: Corners::Round,
            service: Service::Kappalol, fallback: Fallback::Off, domain: DOMAINS[0].into(),
            litter_time: LitterTime::H1, litter_long: true, catbox_album: String::new(), imgbb_link: ImgbbLink::Picture, tmp_time: TmpTime::H1, catbox_hash: Secret::default(),
            imgbb_key: Secret::default(), custom_url: String::new(), custom_field: "file".into(), custom_extra: String::new(),
            custom_header: Secret::default(), custom_link: "link".into(), custom_delete: String::new(), long_links: true, hide_name: true, add_ext: true, strip_exif: true,
            format: LinkFormat::Plain, after: AfterUpload::Link, shrink: Shrink::Never, reuse: true,
            open_after: false, history: true, history_max: 200, expire: Expire::Never, expire_n: 2.0,
            expire_unit: Unit::Hours, check_link: true, retries: 1.0, up_format: UpFormat::Original, up_quality: 0.9, confirm: true, thumbs: true,
            key_snip: Hotkey::default(), key_edit: Hotkey::default(), key_text: Hotkey::default(), key_translate: Hotkey::default(),
            key_pin: Hotkey::default(), key_again: Hotkey::default(),
            key_upload: Hotkey::default(), key_dismiss: Hotkey::default(), key_pause: Hotkey::default(),
            key_settings: Hotkey::default(),
            autostart: true, tray: true, explorer_menu: false, mute_native: false, was_muted: false, tray_click: TrayClick::Uploads, updates: true, update_every: Often::Day, welcomed: false,
        }
    }
}

impl Config {
    /// Pull hand-edited or imported values back into the range the UI allows.
    pub fn sanitize(mut self) -> Self {
        let fix = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.margin_x = fix(self.margin_x, 0.0, 600.0, 16.0);
        self.margin_y = fix(self.margin_y, 0.0, 600.0, 16.0);
        self.scale = fix(self.scale, 0.7, 1.5, 1.0);
        self.sm_tint = fix(self.sm_tint, 0.3, 0.95, 0.62);
        self.sm_shadows = fix(self.sm_shadows, 0.0, 1.0, 1.0);
        self.sm_corners = fix(self.sm_corners, 0.0, 1.0, 1.0);
        self.sm_growth = fix(self.sm_growth, 1.1, 1.8, 1.4);
        self.sm_color &= 0xFFFFFF;
        self.seconds = fix(self.seconds, 2.0, 30.0, 7.0);
        self.done_seconds = fix(self.done_seconds, 2.0, 15.0, 4.0);
        self.opacity = fix(self.opacity, 0.2, 1.0, 0.72);
        self.fail_seconds = fix(self.fail_seconds, 3.0, 30.0, 8.0);
        self.min_size = fix(self.min_size, 0.0, 200.0, 0.0);
        self.volume = fix(self.volume, 0.05, 1.0, 0.5);
        self.delay = fix(self.delay, 0.0, 3.0, 0.0);
        self.speed = fix(self.speed, 0.5, 2.0, 1.0);
        self.ed_size = fix(self.ed_size, 1.0, 40.0, 4.0);
        self.ed_marker = fix(self.ed_marker, 0.1, 0.8, 0.4);
        self.ed_cell = fix(self.ed_cell, 8.0, 60.0, 14.0);
        self.ed_step = self.ed_step.clamp(0, 999);
        (self.ed_color, self.ed_custom) = (self.ed_color & 0xFFFFFF, self.ed_custom & 0xFFFFFF);
        self.jpeg_quality = fix(self.jpeg_quality, 0.3, 1.0, 0.9);
        self.up_quality = fix(self.up_quality, 0.3, 1.0, 0.9);
        self.temp_days = fix(self.temp_days, 1.0, 30.0, 1.0);
        self.cover_size = fix(self.cover_size, 0.6, 1.5, 1.0);
        self.expire_n = fix(self.expire_n, 1.0, 90.0, 2.0).round();
        self.retries = fix(self.retries, 0.0, 5.0, 1.0).round();
        let letters: std::collections::HashSet<char> = self.ed_keys.chars().filter(char::is_ascii_uppercase).collect();
        if letters.len() != TOOL_KEYS.len() || self.ed_keys.len() != TOOL_KEYS.len() {
            self.ed_keys = TOOL_KEYS.into();
        }
        self.max_stack = self.max_stack.clamp(1, 5);
        self.history_max = self.history_max.clamp(10, 1000);
        if !DOMAINS.contains(&self.domain.as_str()) {
            self.domain = DOMAINS[0].into();
        }
        self
    }
    /// How long a new upload should live, in seconds.
    pub fn lifetime(&self, e: Expire) -> Option<u64> {
        Some(match e {
            Expire::Never => return None,
            Expire::M10 => 600,
            Expire::H1 => 3600,
            Expire::Day => 86_400,
            Expire::Week => 7 * 86_400,
            Expire::Month => 30 * 86_400,
            Expire::Custom => {
                self.expire_n as u64
                    * match self.expire_unit {
                        Unit::Minutes => 60,
                        Unit::Hours => 3600,
                        Unit::Days => 86_400,
                    }
            }
        })
    }
    pub fn rule_for(&self, app: &str) -> Action {
        self.rules.iter().find(|r| r.app.eq_ignore_ascii_case(app)).map_or(self.default_action, |r| r.action)
    }
}

/// Domains run by kappalol itself; every upload is reachable on all of them.
pub const DOMAINS: &[&str] = &["kappalol.com", "kappa.gay", "kappa.soy", "failed.gay", "agraelus.gay"];

pub fn dir() -> PathBuf {
    static DIR: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        // A copy from the zip keeps everything next to the program.
        let here = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf()));
        let here = here.filter(|d| d.join("portable.txt").exists()).map(|d| d.join("data"));
        std::env::var_os("HOOKSHOT_DATA").map(PathBuf::from).or(here).unwrap_or_else(own_dir)
    });
    let _ = std::fs::create_dir_all(&*DIR);
    DIR.clone()
}
/// Where an installed copy keeps its settings.
pub fn own_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Hookshot")
}

/// Write to a temporary file first so a crash never leaves a half-written file.
pub fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

pub fn parse(text: &str) -> Result<Config, String> {
    let mut all: serde_json::Map<String, serde_json::Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    // 1.1 and older had one distance for both edges, and only a switch for dragging the picture.
    if let Some(m) = all.remove("margin") {
        for k in ["margin_x", "margin_y"] {
            all.entry(k).or_insert_with(|| m.clone());
        }
    }
    if let Some(out) = all.remove("drag_out") {
        all.entry("drag").or_insert_with(|| if out == false { "Nothing" } else { "Out" }.into());
    }
    if let Ok(c) = serde_json::from_value::<Config>(all.clone().into()) {
        return Ok(c.sanitize());
    }
    // Skip only the values that don't fit, so one of them doesn't reset everything.
    let good = all.into_iter().filter(|(k, v)| {
        let one = serde_json::Map::from_iter([(k.clone(), v.clone())]);
        serde_json::from_value::<Config>(one.into()).inspect_err(|e| crate::log(&format!("ignored setting {k}: {e}"))).is_ok()
    });
    serde_json::from_value::<Config>(serde_json::Map::from_iter(good).into()).map(Config::sanitize).map_err(|e| e.to_string())
}

fn load() -> Config {
    let path = dir().join("settings.json");
    let Ok(text) = std::fs::read_to_string(&path) else { return Config::default() };
    parse(&text).unwrap_or_else(|e| {
        crate::log(&format!("settings.json is not valid, using defaults: {e}"));
        let _ = std::fs::copy(&path, path.with_extension("bad.json"));
        Config::default()
    })
}

thread_local!(static CFG: RefCell<Option<Rc<Config>>> = const { RefCell::new(None) });

pub fn get() -> Rc<Config> {
    CFG.with(|c| c.borrow_mut().get_or_insert_with(|| Rc::new(load())).clone())
}

/// Returns true when something actually changed.
pub fn set(new: Config) -> bool {
    let new = new.sanitize();
    if *get() == new {
        return false;
    }
    if let Err(e) = write_atomic(&dir().join("settings.json"), serde_json::to_string_pretty(&new).unwrap().as_bytes()) {
        crate::log(&format!("could not save settings: {e}"));
    }
    CFG.with(|c| *c.borrow_mut() = Some(Rc::new(new)));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_and_out_of_range_settings_are_repaired() {
        let c = parse(r#"{"scale": 9, "domain": "evil.example", "theme": "Oled"}"#).unwrap();
        assert_eq!((c.scale, c.domain.as_str(), c.theme), (1.5, "kappalol.com", ThemeId::Oled));
        assert!(c.snips);
        assert!(parse("{ not json").is_err());
        let c = parse(r#"{"accent": "red", "theme": "Oled"}"#).unwrap();
        assert_eq!((c.accent, c.theme), (Config::default().accent, ThemeId::Oled));
    }
    #[test]
    fn settings_from_older_versions_carry_over() {
        let c = parse(r#"{"margin": 40.0, "drag_out": false}"#).unwrap();
        assert_eq!((c.margin_x, c.margin_y, c.drag), (40.0, 40.0, DragPicture::Nothing));
        let c = parse(r#"{"margin": 40.0, "margin_y": 8.0, "drag_out": true}"#).unwrap();
        assert_eq!((c.margin_x, c.margin_y, c.drag), (40.0, 8.0, DragPicture::Out));
    }
    #[test]
    fn secrets_are_encrypted_on_disk_and_read_back() {
        let c = Config { imgbb_key: Secret("abc123".into()), ..Default::default() };
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("abc123") && !format!("{c:?}").contains("abc123"));
        assert_eq!(parse(&json).unwrap(), c);
    }
    #[test]
    fn rules_ignore_case_and_fall_back() {
        let mut c = Config::default();
        c.rules.push(Rule { app: "KeePass.exe".into(), action: Action::Ignore });
        assert!(c.rule_for("keepass.EXE") == Action::Ignore && c.rule_for("x.exe") == Action::Ask);
    }
}
