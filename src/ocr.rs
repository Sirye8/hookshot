//! Reading text from a picture with the recognition built into Windows. Nothing leaves the PC.
use crate::gfx::{self, R, r};
use windows::{
    Globalization::Language,
    Graphics::Imaging::{BitmapDecoder, BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::{OcrEngine, OcrResult},
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream},
};
use windows::core::{HSTRING, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    /// In pixels of the picture.
    pub at: R,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub words: Vec<Word>,
    /// Lines of one paragraph share a number.
    pub block: usize,
}
pub struct Read {
    /// Language the text was read in, such as "en-GB".
    pub lang: String,
    pub lines: Vec<Line>,
}

/// Languages Windows offers an add-on for, with their tags.
pub const ADDONS: &[(&str, &str)] = &[
    ("ar-SA", "Arabic"), ("bg-BG", "Bulgarian"), ("zh-CN", "Chinese (Simplified)"), ("zh-TW", "Chinese (Traditional)"),
    ("hr-HR", "Croatian"), ("cs-CZ", "Czech"), ("da-DK", "Danish"), ("nl-NL", "Dutch"), ("en-US", "English"),
    ("fi-FI", "Finnish"), ("fr-FR", "French"), ("de-DE", "German"), ("el-GR", "Greek"), ("hu-HU", "Hungarian"),
    ("it-IT", "Italian"), ("ja-JP", "Japanese"), ("ko-KR", "Korean"), ("nb-NO", "Norwegian"), ("pl-PL", "Polish"),
    ("pt-BR", "Portuguese (Brazil)"), ("pt-PT", "Portuguese (Portugal)"), ("ro-RO", "Romanian"), ("ru-RU", "Russian"),
    ("sr-Latn-RS", "Serbian (Latin)"), ("sk-SK", "Slovak"), ("sl-SI", "Slovenian"), ("es-ES", "Spanish"),
    ("sv-SE", "Swedish"), ("tr-TR", "Turkish"),
];

/// "German" for "de-DE". Windows knows the names in the user's own language.
pub fn language_name(tag: &str) -> String {
    let name = || Language::CreateLanguage(&HSTRING::from(tag)).and_then(|l| l.DisplayName());
    name().map(|n| n.to_string_lossy()).ok().filter(|n| !n.is_empty()).unwrap_or_else(|| tag.to_string())
}
/// What Windows can read right now: tag and name.
pub fn languages() -> Vec<(String, String)> {
    let go = || -> Result<Vec<(String, String)>> {
        let list = OcrEngine::AvailableRecognizerLanguages()?;
        (0..list.Size()?)
            .map(|i| {
                let l = list.GetAt(i)?;
                Ok((l.LanguageTag()?.to_string_lossy(), l.DisplayName()?.to_string_lossy()))
            })
            .collect()
    };
    go().unwrap_or_default()
}
/// Scripts that write without spaces between words.
pub fn unspaced(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFF9F | 0x20000..=0x3FFFF)
}

const PAD: u32 = 40;

/// Recognition misses short or tightly cropped pictures, so enlarge them and add a border.
/// Also returns how much larger it got.
fn roomy(png: &[u8]) -> Result<(Vec<u8>, f32)> {
    let (p, (w0, _)) = gfx::decode(png, 4000)?;
    let k = if p.w <= 1960 && p.h <= 1960 { 2 } else { 1 };
    let (w, h) = ((p.w * k + PAD * 2) as usize, (p.h * k + PAD * 2) as usize);
    let mut data = p.data[..4].repeat(w * h);
    for y in 0..p.h * k {
        for x in 0..p.w * k {
            let to = ((y + PAD) as usize * w + (x + PAD) as usize) * 4;
            data[to..to + 4].copy_from_slice(&p.at(x / k, y / k));
        }
    }
    let big = gfx::encode_png(&gfx::Pixels { w: w as u32, h: h as u32, data })?;
    Ok((big, (p.w * k) as f32 / w0 as f32))
}

/// Read a picture. `want` is a language tag, or empty to try every installed language.
pub fn read(png: &[u8], want: &str) -> std::result::Result<Read, String> {
    let go = || -> Result<Option<Read>> {
        let (big, k) = roomy(png)?;
        let s = InMemoryRandomAccessStream::new()?;
        let w = DataWriter::CreateDataWriter(&s)?;
        w.WriteBytes(&big)?;
        w.StoreAsync()?.join()?;
        w.DetachStream()?;
        s.Seek(0)?;
        let bmp = BitmapDecoder::CreateAsync(&s)?.join()?.GetSoftwareBitmapAsync()?.join()?;
        let bmp = SoftwareBitmap::Convert(&bmp, BitmapPixelFormat::Bgra8)?;

        let mut tags: Vec<String> = languages().into_iter().map(|l| l.0).collect();
        if tags.iter().any(|t| t == want) {
            tags = vec![want.into()];
        } else if let Ok(mine) = OcrEngine::TryCreateFromUserProfileLanguages().and_then(|e| e.RecognizerLanguage()?.LanguageTag()) {
            // The user's own language goes first and wins a tie.
            let mine = mine.to_string_lossy();
            tags.sort_by_key(|t| *t != mine);
        }
        // English in two flavours reads the same.
        let mut seen = vec![];
        tags.retain(|t| {
            let root = if t.starts_with("zh") { t.as_str() } else { t.split('-').next().unwrap_or(t) }.to_string();
            let new = !seen.contains(&root);
            seen.push(root);
            new
        });
        let mut best: Option<(f32, Read)> = None;
        for t in tags {
            let Ok(engine) = OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from(&t))?) else { continue };
            let lines = take(&engine.RecognizeAsync(&bmp)?.join()?, k)?;
            let mark = score(&lines);
            if best.as_ref().is_none_or(|b| mark > b.0 * 1.05) {
                best = Some((mark, Read { lang: t, lines }));
            }
        }
        Ok(best.map(|b| b.1))
    };
    match go() {
        Ok(Some(r)) if r.lines.is_empty() => Err("There's no readable text in this picture.".into()),
        Ok(Some(mut r)) => {
            order(&mut r.lines);
            paragraphs(&mut r.lines);
            Ok(r)
        }
        Ok(None) => Err("Windows can't read text yet. Add a language in Hookshot's Text settings.".into()),
        Err(e) => {
            crate::log(&format!("text recognition failed: {e}"));
            Err("Windows couldn't read this picture.".into())
        }
    }
}

fn take(res: &OcrResult, k: f32) -> Result<Vec<Line>> {
    let mut out = vec![];
    for l in res.Lines()? {
        let mut words = vec![];
        for w in l.Words()? {
            let b = w.BoundingRect()?;
            let pad = PAD as f32;
            let at = r((b.X - pad) / k, (b.Y - pad) / k, b.Width / k, b.Height / k);
            words.push(Word { text: w.Text()?.to_string_lossy(), at });
        }
        words.retain(|w| !w.text.trim().is_empty());
        if !words.is_empty() {
            out.push(Line { words, block: 0 });
        }
    }
    Ok(out)
}

/// How much this looks like real words. An engine for the wrong script returns mixed-up letters.
fn score(lines: &[Line]) -> f32 {
    let word = |w: &Word| -> f32 {
        let c: Vec<char> = w.text.trim_matches(|c: char| c.is_ascii_punctuation()).chars().collect();
        let letters = c.iter().filter(|c| c.is_alphabetic()).count();
        let odd = c.iter().filter(|c| !c.is_alphanumeric() && !"'-./:@_\u{2019}".contains(**c)).count();
        // A capital after a small letter, or a digit among letters, hardly happens in real text.
        let jumps = c.windows(2).filter(|p| p[0].is_lowercase() && p[1].is_uppercase() || p[0].is_alphabetic() && p[1].is_numeric()).count();
        letters as f32 - 2.0 * odd as f32 - 2.5 * jumps as f32
    };
    lines.iter().flat_map(|l| &l.words).map(word).sum()
}

impl Line {
    pub fn area(&self) -> R {
        let x = self.words.iter().map(|w| w.at.x).fold(f32::MAX, f32::min);
        let y = self.words.iter().map(|w| w.at.y).fold(f32::MAX, f32::min);
        let x1 = self.words.iter().map(|w| w.at.right()).fold(f32::MIN, f32::max);
        let y1 = self.words.iter().map(|w| w.at.bottom()).fold(f32::MIN, f32::max);
        r(x, y, x1 - x, y1 - y)
    }
}
/// Does a space belong between these two?
pub fn space(a: &str, b: &str) -> bool {
    match (a.chars().last(), b.chars().next()) {
        (Some(a), Some(b)) => !(unspaced(a) && unspaced(b)),
        _ => false,
    }
}

/// Words far apart on one row, like a menu bar, come back as separate lines in any order.
fn order(lines: &mut [Line]) {
    let a: Vec<R> = lines.iter().map(Line::area).collect();
    let top = a.iter().map(|a| a.y).fold(0.0, f32::max);
    let bottom = a.iter().map(|a| a.bottom()).fold(f32::MAX, f32::min);
    if top < bottom {
        lines.sort_by(|a, b| a.area().x.total_cmp(&b.area().x));
    }
}

/// Find lines that run on into each other, so they can be joined and translated as one.
fn paragraphs(lines: &mut [Line]) {
    let mut block = 0;
    let mut right = lines[0].area().right();
    for i in 1..lines.len() {
        let (a, b) = (lines[i - 1].area(), lines[i].area());
        let h = a.h.min(b.h);
        let gap = b.y - a.bottom();
        let edge = right.max(b.right());
        let alike = a.h.max(b.h) < h * 1.5 && gap > -0.5 * h && gap < 0.9 * h && (b.x - a.x).abs() < 2.0 * h;
        // If the next word would still have fitted, the line was broken on purpose.
        let full = a.right() + lines[i].words[0].at.w + 0.4 * h > edge;
        if alike && full {
            right = edge;
        } else {
            block += 1;
            right = b.right();
        }
        lines[i].block = block;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line(x: f32, y: f32, words: &[&str]) -> Line {
        let mut at = x;
        let words = words.iter().map(|t| {
            let w = t.len() as f32 * 8.0;
            let a = r(at, y, w, 14.0);
            at += w + 5.0;
            Word { text: t.to_string(), at: a }
        });
        Line { words: words.collect(), block: 0 }
    }
    #[test]
    fn running_text_is_one_block_and_lists_are_not() {
        let mut l = vec![
            line(10.0, 10.0, &["Some", "words", "that", "fill", "the", "line"]),
            line(10.0, 30.0, &["and", "continue", "on", "the", "next", "one"]),
            line(10.0, 50.0, &["until", "done."]),
            line(10.0, 120.0, &["Apples"]),
            line(10.0, 140.0, &["Pears", "and", "more"]),
        ];
        paragraphs(&mut l);
        assert_eq!(l.iter().map(|l| l.block).collect::<Vec<_>>(), [0, 0, 0, 1, 2]);
    }
    #[test]
    fn wrong_scripts_score_lower() {
        let good = [line(0.0, 0.0, &["Привет", "мир"])];
        let bad = [line(0.0, 0.0, &["npMBeT", "MMp"])];
        assert!(score(&good) > score(&bad));
        assert_eq!((space("日", "本"), space("a", "本"), space("", "b")), (false, true, false));
    }
}
