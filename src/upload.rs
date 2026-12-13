//! The upload services. Each one only differs in its request and in how the reply is read.
use crate::{
    config::{Config, ImgbbLink, LinkFormat, LitterTime, Service, TmpTime},
    net,
};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Info {
    pub about: &'static str,
    pub max_mb: usize,
}
pub fn info(s: Service) -> Info {
    let (about, max_mb) = match s {
        Service::Kappalol => ("Free, no account. Uploads can be deleted.", 100),
        Service::Litterbox => ("Temporary links, no account. Can't be deleted early.", 1024),
        Service::Tmpfiles => ("Temporary links to a page with the image. Can't be deleted early.", 100),
        Service::Catbox => ("Keeps files until unused for 2 years. Deleting needs an account.", 200),
        Service::Imgbb => ("Needs a free API key from api.imgbb.com.", 32),
        Service::Custom => ("Any server that takes a file upload and replies with a link.", 1024),
    };
    Info { about, max_mb }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub service: Service,
    pub link: String,
    /// What the service needs to delete it later; empty when it can't be deleted.
    pub delete: String,
    /// It's online, but something about it needs a look: what, and why.
    pub warn: Option<(&'static str, String)>,
}
#[derive(Debug)]
pub struct Fail {
    pub why: String,
    /// Worth another try: nothing was wrong with the picture or the settings.
    pub again: bool,
}
impl From<String> for Fail {
    fn from(why: String) -> Fail {
        Fail { why, again: false }
    }
}
impl From<&str> for Fail {
    fn from(why: &str) -> Fail {
        why.to_string().into()
    }
}

pub struct Job<'a> {
    pub data: &'a [u8],
    pub name: &'a str,
    pub ext: &'a str,
    /// How long to keep it, in seconds, when asked for. Services that only offer fixed times get the next longer one.
    pub life: Option<u64>,
}

struct Form {
    edge: String,
    body: Vec<u8>,
}
impl Form {
    fn new() -> Form {
        use std::hash::{BuildHasher, Hasher};
        let n = std::collections::hash_map::RandomState::new().build_hasher().finish();
        Form { edge: format!("hookshot{n:016x}"), body: vec![] }
    }
    fn field(mut self, name: &str, value: &str) -> Form {
        let part =
            format!("--{}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n", self.edge);
        self.body.extend_from_slice(part.as_bytes());
        self
    }
    fn file(mut self, field: &str, name: &str, ext: &str, data: &[u8]) -> Form {
        let kind = match ext {
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "bmp" => "image/bmp",
            _ => "image/png",
        };
        let head = format!(
            "--{}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {kind}\r\n\r\n",
            self.edge,
            clean(field),
            clean(name)
        );
        self.body.extend_from_slice(head.as_bytes());
        self.body.extend_from_slice(data);
        self.body.extend_from_slice(b"\r\n");
        self
    }
    fn end(mut self) -> (String, Vec<u8>) {
        self.body.extend_from_slice(format!("--{}--\r\n", self.edge).as_bytes());
        (format!("Content-Type: multipart/form-data; boundary={}", self.edge), self.body)
    }
}
/// Quotes and line breaks would let a file name rewrite the request.
fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_control() || matches!(c, '"' | '\\') { '_' } else { c }).collect()
}

/// Follow a dotted path such as `data.links.0.url`.
fn pick<'a>(v: &'a Value, path: &str) -> Option<&'a str> {
    path.split('.')
        .try_fold(v, |v, k| v.get(k).or_else(|| k.parse::<usize>().ok().and_then(|i| v.get(i))))
        .and_then(Value::as_str)
}

pub fn send(
    s: Service,
    c: &Config,
    job: &Job,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32),
) -> Result<Done, Fail> {
    let mb = info(s).max_mb;
    if job.data.len() > mb * 1024 * 1024 {
        return Err(format!("This is over the {mb} MB limit.").into());
    }
    let name = if c.hide_name { format!("image.{}", job.ext) } else { job.name.to_string() };
    let form = Form::new();
    let mut extra = String::new();
    let (url, form) = match s {
        Service::Kappalol => {
            let q: Vec<&str> = [
                (c.hide_name, "skip-cd=true"),
                (c.long_links, "long-id=true"),
            ]
            .iter()
            .filter_map(|(on, q)| on.then_some(*q))
            .collect();
            let q = if q.is_empty() { String::new() } else { format!("?{}", q.join("&")) };
            (format!("https://kappalol.com/api/upload{q}"), form.file("file", &name, job.ext, job.data))
        }
        Service::Litterbox => (
            "https://litterbox.catbox.moe/resources/internals/api.php".into(),
            form.field("reqtype", "fileupload").field("time", litter(c, job.life).code()).field("fileNameLength", if c.litter_long { "16" } else { "6" }).file(
                "fileToUpload",
                &name,
                job.ext,
                job.data,
            ),
        ),
        Service::Catbox => {
            let mut f = form.field("reqtype", "fileupload");
            if !c.catbox_hash.0.is_empty() {
                f = f.field("userhash", &clean(&c.catbox_hash.0));
            }
            ("https://catbox.moe/user/api.php".into(), f.file("fileToUpload", &name, job.ext, job.data))
        }
        Service::Tmpfiles => (
            "https://tmpfiles.org/api/v1/upload".into(),
            form.field("expire", &tmp(c, job.life).seconds().to_string()).file("file", &name, job.ext, job.data),
        ),
        Service::Imgbb => {
            if c.imgbb_key.0.is_empty() {
                return Err("Add your ImgBB API key in settings first.".into());
            }
            // Sent in the body rather than the address, so it doesn't end up in server logs.
            let mut f = form.field("key", &clean(&c.imgbb_key.0));
            if let Some(n) = job.life {
                f = f.field("expiration", &n.clamp(60, 15_552_000).to_string());
            }
            ("https://api.imgbb.com/1/upload".into(), f.file("image", &name, job.ext, job.data))
        }
        Service::Custom => {
            if c.custom_url.is_empty() {
                return Err("Set up your custom service in settings first.".into());
            }
            let h = c.custom_header.0.trim();
            if !h.is_empty() {
                if !h.contains(':') || h.contains(['\r', '\n']) {
                    return Err("The custom header should look like Name: value.".into());
                }
                extra = format!("\r\n{h}");
            }
            let field = if c.custom_field.is_empty() { "file" } else { &c.custom_field };
            // Extra fields look like a web address: key=value&other=value.
            let form = c.custom_extra.split('&').filter_map(|p| p.split_once('=')).fold(form, |f, (k, v)| f.field(&clean(k.trim()), &clean(v.trim())));
            (c.custom_url.clone(), form.file(field, &name, job.ext, job.data))
        }
    };
    let (head, body) = form.end();
    let mut all = false;
    let watch = |k: f32| {
        all = k >= 1.0;
        progress(k);
    };
    // Once everything is sent it may have arrived, and trying again could upload it twice.
    let sent = net::request("POST", &url, &(head + &extra), &body, cancel, watch);
    let reply = sent.map_err(|why| Fail { why, again: !all })?;
    if cancel.load(Ordering::Relaxed) {
        // Finished before the cancel got through: take it down again.
        if let Ok(d) = read(s, c, job.ext, &reply) {
            let _ = delete(&d.service, &d.link, &d.delete, c);
        }
        return Err("Cancelled.".into());
    }
    read(s, c, job.ext, &reply).map_err(|why| Fail { why, again: reply.status >= 500 })
}
pub fn litter(c: &Config, life: Option<u64>) -> LitterTime {
    match life {
        None => c.litter_time,
        Some(..=3600) => LitterTime::H1,
        Some(..=43_200) => LitterTime::H12,
        Some(..=86_400) => LitterTime::H24,
        _ => LitterTime::H72,
    }
}
pub fn tmp(c: &Config, life: Option<u64>) -> TmpTime {
    match life {
        None => c.tmp_time,
        Some(..=600) => TmpTime::M10,
        Some(..=1800) => TmpTime::M30,
        Some(..=3600) => TmpTime::H1,
        Some(..=21_600) => TmpTime::H6,
        Some(..=43_200) => TmpTime::H12,
        Some(..=86_400) => TmpTime::H24,
        _ => TmpTime::H48,
    }
}
/// Seconds until it goes away, either by itself or because Hookshot deletes it.
pub fn lifetime(c: &Config, d: &Done, life: Option<u64>) -> Option<u64> {
    match d.service {
        Service::Litterbox => Some(match litter(c, life) {
            LitterTime::H1 => 3600,
            LitterTime::H12 => 43_200,
            LitterTime::H24 => 86_400,
            LitterTime::H72 => 259_200,
        }),
        Service::Tmpfiles => Some(tmp(c, life).seconds()),
        Service::Imgbb => life,
        _ if can_delete(d.service, &d.delete) => life,
        _ => None,
    }
}

/// Open the link like a visitor would and make sure the picture is there.
pub fn check(s: Service, link: &str) -> Result<(), String> {
    let mut why = String::new();
    // Some services need a moment before a new upload shows up.
    for wait in [0, 600, 1500, 3000] {
        std::thread::sleep(std::time::Duration::from_millis(wait));
        match works(s, link) {
            Ok(()) => return Ok(()),
            Err(e) => why = e,
        }
    }
    Err(why)
}
/// One look at a link.
pub fn works(s: Service, link: &str) -> Result<(), String> {
    let r = net::look(link)?;
    match r.status {
        200..300 => {
            let page = (matches!(s, Service::Tmpfiles | Service::Custom) || link.starts_with("https://ibb.co/")) && r.kind.starts_with("text/html");
            if r.kind.starts_with("image/") || page { Ok(()) } else { Err("It opens, but doesn't show a picture.".into()) }
        }
        // A guard against robots says nothing about visitors.
        403 | 429 => {
            crate::log(&format!("could not check the link: the service answered {}", r.status));
            Ok(())
        }
        n => Err(format!("It answered {n} when opened.")),
    }
}

/// Turn a reply into a link. The reply is untrusted: only a plausible web address gets through.
fn read(s: Service, c: &Config, ext: &str, r: &net::Reply) -> Result<Done, String> {
    let text = r.body.trim();
    let json: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    if !(200..300).contains(&r.status) {
        let why = ["error.message", "error", "message", "status_txt"].iter().find_map(|p| pick(&json, p));
        let why = why.map(|w| format!(" {}", w.chars().filter(|c| !c.is_control()).take(80).collect::<String>()));
        let why = why.unwrap_or_default();
        return Err(match r.status {
            413 => "The service says this image is too large.".into(),
            429 => "Too many uploads. Wait a minute and try again.".into(),
            500..=599 => format!("The service is having problems ({}).", r.status),
            n => format!("The service refused the upload ({n}).{why}"),
        });
    }
    let (link, delete) = match s {
        Service::Kappalol => (pick(&json, "link"), pick(&json, "key")),
        Service::Litterbox => (Some(text), None),
        // Anonymous uploads can't be deleted.
        Service::Catbox => (Some(text), (!c.catbox_hash.0.is_empty()).then_some(text)),
        Service::Tmpfiles => (pick(&json, "data.url"), None),
        Service::Imgbb => (
            match c.imgbb_link {
                ImgbbLink::Picture => None,
                // Small pictures have no smaller version.
                ImgbbLink::Medium => pick(&json, "data.medium.url"),
                ImgbbLink::Page => pick(&json, "data.url_viewer"),
            }
            .or_else(|| pick(&json, "data.url")),
            pick(&json, "data.delete_url"),
        ),
        Service::Custom if c.custom_link.is_empty() => (Some(text), None),
        Service::Custom => (pick(&json, &c.custom_link), pick(&json, &c.custom_delete)),
    };
    let link = link.filter(|l| is_link(l)).ok_or("The service replied without a link.")?;
    let delete = delete.filter(|d| !d.is_empty() && d.len() < 600 && !d.chars().any(char::is_control));
    Ok(Done { service: s, link: finish(s, c, ext, link), delete: delete.unwrap_or("").into(), warn: None })
}

pub fn is_link(l: &str) -> bool {
    l.len() < 600 && net::parse_url(l).is_ok()
}

fn finish(s: Service, c: &Config, ext: &str, link: &str) -> String {
    if s != Service::Kappalol {
        return link.into();
    }
    let id = link.rsplit('/').next().unwrap_or("").split('.').next().unwrap_or("");
    format!("https://{}/{id}{}", c.domain, if c.add_ext { format!(".{ext}") } else { String::new() })
}

/// The short code of a Catbox album, from the code itself or the album's address.
fn album(t: &str) -> String {
    t.trim().trim_end_matches('/').rsplit('/').next().unwrap_or("").chars().filter(char::is_ascii_alphanumeric).collect()
}
/// Put a new Catbox upload into the album from the settings, if there is one.
pub fn to_album(c: &Config, d: &Done) -> Result<(), String> {
    let (short, hash) = (album(&c.catbox_album), &c.catbox_hash.0);
    if d.service != Service::Catbox || short.is_empty() || hash.is_empty() {
        return Ok(());
    }
    let file = d.link.rsplit('/').next().unwrap_or("");
    let f = Form::new().field("reqtype", "addtoalbum").field("userhash", &clean(hash));
    let (head, body) = f.field("short", &short).field("files", &clean(file)).end();
    let r = net::request("POST", "https://catbox.moe/user/api.php", &head, &body, &AtomicBool::new(false), |_| ())?;
    if (200..300).contains(&r.status) { Ok(()) } else { Err(format!("Catbox refused it ({}).", r.status)) }
}

/// Remove an upload from its service. Safe to call off the UI thread.
pub fn delete(s: &Service, link: &str, key: &str, c: &Config) -> Result<(), String> {
    let no = AtomicBool::new(false);
    let r = match s {
        Service::Kappalol if !key.is_empty() => {
            let url = format!("https://kappalol.com/api/delete?key={}", net::encode(key));
            net::request("POST", &url, "", &[], &no, |_| ())?
        }
        Service::Catbox if !c.catbox_hash.0.is_empty() => {
            let file = link.rsplit('/').next().unwrap_or("");
            let f = Form::new().field("reqtype", "deletefiles").field("userhash", &clean(&c.catbox_hash.0));
            let (head, body) = f.field("files", &clean(file)).end();
            net::request("POST", "https://catbox.moe/user/api.php", &head, &body, &no, |_| ())?
        }
        _ => return Err("This service can't delete uploads from here.".into()),
    };
    // Already gone counts as deleted.
    if (200..300).contains(&r.status) || matches!(r.status, 404 | 410) {
        Ok(())
    } else {
        Err(format!("The service couldn't delete it ({}).", r.status))
    }
}

/// Can Hookshot delete it itself, or only send you to a page that can?
pub fn can_delete(s: Service, key: &str) -> bool {
    !key.is_empty() && matches!(s, Service::Kappalol | Service::Catbox)
}

pub fn format_link(link: &str, f: LinkFormat) -> String {
    match f {
        LinkFormat::Plain => link.into(),
        LinkFormat::Markdown => format!("![]({link})"),
        LinkFormat::Html => format!("<img src=\"{}\" alt=\"\">", link.replace('&', "&amp;").replace('"', "&quot;")),
        LinkFormat::BbCode => format!("[img]{link}[/img]"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn album_codes_come_from_addresses_too() {
        assert!(album("pd412w") == "pd412w" && album(" https://catbox.moe/c/pd412w/ ") == "pd412w" && album("").is_empty());
    }
    #[test]
    fn imgbb_links_follow_the_setting() {
        let r = reply(200, r#"{"data":{"url":"https://i.ibb.co/a/b.png","url_viewer":"https://ibb.co/a"}}"#);
        let get = |imgbb_link| read(Service::Imgbb, &Config { imgbb_link, ..Config::default() }, "png", &r).unwrap().link;
        assert_eq!(get(ImgbbLink::Page), "https://ibb.co/a");
        assert!(get(ImgbbLink::Picture) == "https://i.ibb.co/a/b.png" && get(ImgbbLink::Medium) == "https://i.ibb.co/a/b.png");
    }
    fn reply(status: u32, body: &str) -> net::Reply {
        net::Reply { status, body: body.into(), kind: String::new() }
    }
    #[test]
    fn replies_become_links() {
        let mut c = Config { domain: "kappa.soy".into(), ..Default::default() };
        let k = read(Service::Kappalol, &c, "png", &reply(200, r#"{"link":"https://kappalol.com/AbC1","key":"k"}"#)).unwrap();
        assert_eq!((k.link.as_str(), k.delete.as_str()), ("https://kappa.soy/AbC1.png", "k"));
        let t = reply(200, r#"{"data":{"url":"https://tmpfiles.org/x/a.png"}}"#);
        assert_eq!(read(Service::Tmpfiles, &c, "png", &t).unwrap().link, "https://tmpfiles.org/x/a.png");
        c.custom_link = "files.0.url".into();
        let u = reply(201, r#"{"files":[{"url":"https://i.example/a"}]}"#);
        assert_eq!(read(Service::Custom, &c, "png", &u).unwrap().link, "https://i.example/a");
    }
    #[test]
    fn times_become_what_each_service_offers() {
        let c = Config::default();
        assert!(litter(&c, None) == c.litter_time && litter(&c, Some(7200)) == LitterTime::H12 && litter(&c, Some(9_999_999)) == LitterTime::H72);
        assert!(tmp(&c, Some(600)) == TmpTime::M10 && tmp(&c, Some(601)) == TmpTime::M30 && tmp(&c, Some(9_999_999)) == TmpTime::H48);
        let d = |service, delete: &str| Done { service, link: String::new(), delete: delete.into(), warn: None };
        assert_eq!(lifetime(&c, &d(Service::Kappalol, "k"), Some(600)), Some(600));
        assert_eq!(lifetime(&c, &d(Service::Catbox, ""), Some(600)), None);
    }
    #[test]
    fn bad_replies_are_refused() {
        let c = Config { custom_link: String::new(), ..Default::default() };
        for body in ["", "No file!", "javascript:alert(1)", "file:///c:/x", "http://plain.example/a", "https://a b"] {
            assert!(read(Service::Custom, &c, "png", &reply(200, body)).is_err(), "{body}");
        }
        assert!(read(Service::Kappalol, &c, "png", &reply(200, "<html>")).is_err());
        assert!(read(Service::Litterbox, &c, "png", &reply(412, "No file!")).unwrap_err().contains("412"));
    }
    #[test]
    fn file_names_cannot_break_the_form() {
        let (_, body) = Form::new().file("file", "a\"\r\nX: y.png", "png", b"data").end();
        let text = String::from_utf8(body).unwrap();
        assert!(text.contains("filename=\"a___X: y.png\""));
    }
}
