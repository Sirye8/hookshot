//! Translation services. Only the recognised text is sent, never the picture.
use crate::{
    config::{Config, Lang, Translator},
    net,
};
use serde_json::{Value, json};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[derive(Debug, PartialEq)]
pub struct Done {
    /// Code of the language it was translated from, as the service names it.
    pub from: String,
    /// One translation for each text that went in.
    pub texts: Vec<String>,
}

/// Characters sent at most, so one picture can't run up a huge request.
const MOST: usize = 20_000;

/// Blocking; call from a worker thread.
pub fn run(c: &Config, to: Lang, texts: &[String], cancel: &AtomicBool) -> Result<Done, String> {
    if texts.iter().map(|t| t.chars().count()).sum::<usize>() > MOST {
        return Err("That's too much text at once. Select a part of the screen with less.".into());
    }
    match c.translator {
        Translator::Google => google(to, texts, cancel),
        Translator::MyMemory => mymemory(to, texts, cancel),
        Translator::DeepL => deepl(c, to, texts, cancel),
    }
}

fn check(r: net::Reply, who: &str) -> Result<Value, String> {
    match r.status {
        200 => serde_json::from_str(&r.body).map_err(|_| format!("{who} sent an unexpected reply.")),
        429 => Err(format!("{who} is asking for a break. Try again in a minute, or pick another translator in settings.")),
        n => Err(format!("{who} couldn't translate this ({n}).")),
    }
}

// ---- Google ----

fn google(to: Lang, texts: &[String], cancel: &AtomicBool) -> Result<Done, String> {
    let mut done = Done { from: String::new(), texts: vec![] };
    for group in groups(texts, 4000) {
        let (from, all) = google_one(to, &group.join("\n"), cancel)?;
        let parts: Vec<String> = all.split('\n').map(|s| s.trim().to_string()).collect();
        if parts.len() == group.len() {
            done.texts.extend(parts);
        } else {
            // It merged or split lines; ask for each one alone so they stay in place.
            for t in group {
                done.texts.push(google_one(to, t, cancel)?.1.trim().into());
            }
        }
        if done.from.is_empty() {
            done.from = from;
        }
    }
    Ok(done)
}
fn google_one(to: Lang, text: &str, cancel: &AtomicBool) -> Result<(String, String), String> {
    let url = format!("https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={}&dt=t", to.code());
    let body = format!("q={}", net::encode(text));
    let head = "Content-Type: application/x-www-form-urlencoded;charset=UTF-8";
    google_reply(&check(net::request("POST", &url, head, body.as_bytes(), cancel, |_| ())?, "Google")?)
}
fn google_reply(v: &Value) -> Result<(String, String), String> {
    let parts = v[0].as_array().ok_or("Google sent an unexpected reply.")?;
    let text = parts.iter().filter_map(|p| p[0].as_str()).collect();
    Ok((v[2].as_str().unwrap_or("").into(), text))
}
/// Fill requests with whole texts up to a limit.
fn groups(texts: &[String], most: usize) -> Vec<&[String]> {
    let (mut out, mut from, mut size) = (vec![], 0, 0);
    for (i, t) in texts.iter().enumerate() {
        if i > from && size + t.len() > most {
            out.push(&texts[from..i]);
            (from, size) = (i, 0);
        }
        size += t.len() + 1;
    }
    if from < texts.len() {
        out.push(&texts[from..]);
    }
    out
}

// ---- MyMemory ----

fn mymemory(to: Lang, texts: &[String], cancel: &AtomicBool) -> Result<Done, String> {
    // One request per text, so run a few side by side.
    let next = AtomicUsize::new(0);
    let all = Mutex::new(vec![(String::new(), String::new()); texts.len()]);
    let work = || -> Result<(), String> {
        loop {
            let n = next.fetch_add(1, Ordering::Relaxed);
            let Some(t) = texts.get(n) else { return Ok(()) };
            let one = mymemory_one(to, t, cancel).inspect_err(|_| next.store(texts.len(), Ordering::Relaxed))?;
            all.lock().unwrap()[n] = one;
        }
    };
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..texts.len().min(4)).map(|_| s.spawn(work)).collect();
        threads.into_iter().try_for_each(|t| t.join().unwrap_or(Err("Translating stopped unexpectedly.".into())))
    })?;
    let all = all.into_inner().unwrap();
    // The longest text gives the best guess at the language.
    let longest = (0..texts.len()).max_by_key(|n| texts[*n].len()).unwrap_or(0);
    let from = all.get(longest).map_or(String::new(), |a| a.0.clone());
    Ok(Done { from, texts: all.into_iter().map(|a| a.1).collect() })
}
fn mymemory_one(to: Lang, t: &str, cancel: &AtomicBool) -> Result<(String, String), String> {
    let (mut from, mut all) = (String::new(), String::new());
    // It takes at most 500 bytes at a time.
    for piece in pieces(t, 450) {
        let url = format!("https://api.mymemory.translated.net/get?q={}&langpair=Autodetect%7C{}", net::encode(&piece), to.code());
        let v = check(net::request("GET", &url, "", &[], cancel, |_| ())?, "MyMemory")?;
        let ok = v["responseStatus"].as_u64().or_else(|| v["responseStatus"].as_str()?.parse().ok()) == Some(200);
        let text = v["responseData"]["translatedText"].as_str().unwrap_or("");
        if v["quotaFinished"].as_bool() == Some(true) || text.starts_with("MYMEMORY WARNING") {
            return Err("MyMemory's free limit for today is used up. Pick another translator in settings.".into());
        }
        // It refuses to translate a language into itself.
        let same = text.contains("PLEASE SELECT TWO DISTINCT LANGUAGES");
        if !ok && !same {
            return Err("MyMemory couldn't translate this.".into());
        }
        if from.is_empty() {
            let d = v["responseData"]["detectedLanguage"].as_str().or(v["detectedLanguage"].as_str());
            from = if same { to.code() } else { d.unwrap_or("") }.into();
        }
        if !all.is_empty() {
            all.push(' ');
        }
        all += if same { &piece } else { text };
    }
    Ok((from, all))
}
/// Cut at spaces so every piece stays under `most` bytes.
fn pieces(t: &str, most: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for w in t.split_whitespace() {
        // Text without spaces still has to be cut somewhere.
        let mut rest = w;
        while !rest.is_empty() {
            let cut = if rest.len() <= most { rest.len() } else { (0..=most).rev().find(|i| rest.is_char_boundary(*i)).unwrap() };
            let last = out.last_mut().unwrap();
            if last.is_empty() {
                last.push_str(&rest[..cut]);
            } else if last.len() + cut < most {
                last.push(' ');
                last.push_str(&rest[..cut]);
            } else {
                out.push(rest[..cut].into());
            }
            rest = &rest[cut..];
        }
    }
    out
}

// ---- DeepL ----

fn deepl(c: &Config, to: Lang, texts: &[String], cancel: &AtomicBool) -> Result<Done, String> {
    let key = c.deepl_key.0.trim();
    if key.is_empty() {
        return Err("Add your DeepL key in settings first.".into());
    }
    if key.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("That DeepL key doesn't look right. Copy it again from your DeepL account.".into());
    }
    let target = match to {
        Lang::En => "EN-US",
        Lang::Zh => "ZH-HANS",
        Lang::ZhT => "ZH-HANT",
        Lang::Nb => "NB",
        Lang::Pt => "PT-PT",
        Lang::PtB => "PT-BR",
        l => &l.code().to_uppercase(),
    };
    // Free keys end in ":fx" and only work on their own address.
    let host = if key.ends_with(":fx") { "api-free.deepl.com" } else { "api.deepl.com" };
    let head = format!("Authorization: DeepL-Auth-Key {key}\r\nContent-Type: application/json");
    let mut done = Done { from: String::new(), texts: vec![] };
    for group in texts.chunks(50) {
        let body = json!({ "text": group, "target_lang": target }).to_string();
        let r = net::request("POST", &format!("https://{host}/v2/translate"), &head, body.as_bytes(), cancel, |_| ())?;
        if r.status == 403 {
            return Err("DeepL didn't accept the key. Check it in settings.".into());
        }
        if r.status == 456 {
            return Err("Your DeepL limit for this month is used up.".into());
        }
        let v = check(r, "DeepL")?;
        let list = v["translations"].as_array().filter(|l| l.len() == group.len()).ok_or("DeepL sent an unexpected reply.")?;
        if done.from.is_empty() {
            done.from = list[0]["detected_source_language"].as_str().unwrap_or("").to_lowercase();
        }
        done.texts.extend(list.iter().map(|t| t["text"].as_str().unwrap_or("").to_string()));
    }
    Ok(done)
}

/// Same language, whatever the region: "pt-BR" and "pt".
pub fn same(a: &str, b: &str) -> bool {
    let root = |s: &str| s.split(['-', '_']).next().unwrap_or("").to_lowercase().replace("nb", "no");
    !a.is_empty() && root(a) == root(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn google_replies_are_read() {
        let v = serde_json::from_str(r#"[[["Good morning\n","Guten Morgen\n",null],["Two","Zwei",null]],null,"de"]"#).unwrap();
        assert_eq!(google_reply(&v).unwrap(), ("de".into(), "Good morning\nTwo".into()));
        assert!(google_reply(&Value::Null).is_err());
    }
    #[test]
    fn text_is_cut_to_fit() {
        let t = "eins zwei drei vier";
        assert_eq!(pieces(t, 10), ["eins zwei", "drei vier"]);
        let long = "ü".repeat(40);
        let p = pieces(&long, 25);
        assert!(p.iter().all(|p| p.len() <= 25) && p.concat() == long);
        let texts: Vec<String> = ["aaaa", "bbbb", "cc"].map(String::from).into();
        assert_eq!(groups(&texts, 9).iter().map(|g| g.len()).collect::<Vec<_>>(), [2, 1]);
        assert!(same("pt-BR", "pt") && same("nb", "no") && !same("de", "en") && !same("", ""));
    }
}
