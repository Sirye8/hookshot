//! HTTPS through WinHTTP: the system's own TLS, certificates and proxy settings, no extra libraries.
use std::{ffi::c_void, sync::atomic::*};
use windows::Win32::Networking::WinHttp::*;
use windows::core::*;

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
impl Handle {
    fn new(h: *mut c_void) -> std::result::Result<Handle, String> {
        if h.is_null() { Err(explain(&Error::from_thread())) } else { Ok(Handle(h)) }
    }
}

fn explain(e: &Error) -> String {
    match (e.code().0 as u32) & 0xFFFF {
        12002 => "The server took too long to answer.".into(),
        12007 | 12029 => "Can't reach the server. Check your connection.".into(),
        12030 | 12152 => "The connection was cut off.".into(),
        12157 | 12175 => "A secure connection couldn't be made.".into(),
        n => format!("Network error {n}."),
    }
}

#[derive(Debug, PartialEq)]
pub struct Url {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub path: String,
}

/// Plain http is only accepted for a server on this PC.
pub fn parse_url(u: &str) -> std::result::Result<Url, String> {
    let (tls, rest) = if let Some(r) = u.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = u.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("The address must start with https://".into());
    };
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (auth, path) = rest.split_at(cut);
    if auth.contains('@') || u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("That address isn't valid.".into());
    }
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().map_err(|_| "That port isn't valid.")?),
        None => (auth, if tls { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err("That address isn't valid.".into());
    }
    if !tls && !matches!(host, "localhost" | "127.0.0.1") {
        return Err("Use https:// so your snips are encrypted on the way.".into());
    }
    let path = path.split('#').next().unwrap_or("");
    let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    Ok(Url { host: host.into(), port, tls, path })
}

pub struct Reply {
    pub status: u32,
    pub body: String,
    /// Content type, such as "image/png".
    pub kind: String,
}

/// Look at what a link answers with, without downloading all of it.
pub fn look(url: &str) -> std::result::Result<Reply, String> {
    send("GET", url, "", &[], &AtomicBool::new(false), |_| (), true)
}

/// Blocking request; call from a worker thread. `progress` gets 0..1 as the body is sent.
pub fn request(
    method: &str,
    url: &str,
    headers: &str,
    body: &[u8],
    cancel: &AtomicBool,
    progress: impl FnMut(f32),
) -> std::result::Result<Reply, String> {
    send(method, url, headers, body, cancel, progress, false)
}
fn send(
    method: &str,
    url: &str,
    headers: &str,
    body: &[u8],
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32),
    glance: bool,
) -> std::result::Result<Reply, String> {
    let u = parse_url(url)?;
    let stop = || if cancel.load(Ordering::Relaxed) { Err("Cancelled.".to_string()) } else { Ok(()) };
    let err = |e: Error| explain(&e);
    unsafe {
        let agent = HSTRING::from(concat!("Hookshot/", env!("CARGO_PKG_VERSION")));
        let session =
            Handle::new(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 8_000, 8_000, 30_000, 30_000).map_err(err)?;
        let conn = Handle::new(WinHttpConnect(session.0, &HSTRING::from(&u.host), u.port, 0))?;
        let flags = if u.tls { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let req = Handle::new(WinHttpOpenRequest(
            conn.0,
            &HSTRING::from(method),
            &HSTRING::from(&u.path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ))?;
        // Uploads and keys go to the address they were meant for and nowhere else.
        if method != "GET" || !headers.is_empty() {
            let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
            WinHttpSetOption(Some(req.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&never)).map_err(err)?;
        }
        let wide: Vec<u16> = headers.encode_utf16().collect();
        let head = (!wide.is_empty()).then_some(&wide[..]);
        WinHttpSendRequest(req.0, head, None, 0, body.len() as u32, 0).map_err(err)?;
        let mut sent = 0usize;
        for part in body.chunks(32 * 1024) {
            stop()?;
            let mut n = 0;
            WinHttpWriteData(req.0, Some(part.as_ptr() as _), part.len() as u32, &mut n).map_err(err)?;
            if n as usize != part.len() {
                return Err("The connection was cut off.".into());
            }
            sent += part.len();
            progress(sent as f32 / body.len() as f32);
        }
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(err)?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut _ as _),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(err)?;
        // Missing on some replies, which is fine.
        let (mut kind, mut size) = ([0u16; 80], 160u32);
        let typed = WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_CONTENT_TYPE,
            PCWSTR::null(),
            Some(kind.as_mut_ptr() as _),
            &mut size,
            std::ptr::null_mut(),
        );
        let kind = if typed.is_ok() { String::from_utf16_lossy(&kind[..size as usize / 2]).to_lowercase() } else { String::new() };
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            stop()?;
            let mut n = 0;
            WinHttpReadData(req.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n).map_err(err)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
            if glance {
                break;
            }
            // Upload replies are tiny; anything bigger is not for us.
            if out.len() > 512 * 1024 {
                return Err("The server sent an unexpected reply.".into());
            }
        }
        Ok(Reply { status, body: String::from_utf8_lossy(&out).into_owned(), kind })
    }
}

/// Percent-encode a query value.
pub fn encode(s: &str) -> String {
    s.bytes().fold(String::new(), |mut o, b| {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { o.push(b as char) } else { o += &format!("%{b:02X}") }
        o
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls() {
        let u = parse_url("https://a.b:8443/x?y=1#z").unwrap();
        assert_eq!(u, Url { host: "a.b".into(), port: 8443, tls: true, path: "/x?y=1".into() });
        assert_eq!(parse_url("https://a.b").unwrap().path, "/");
        assert!(parse_url("http://localhost:3000/up").is_ok());
        for bad in ["http://a.b/", "ftp://a", "https://", "https://u@a.b/", "https://a b/", "https://a:x/"] {
            assert!(parse_url(bad).is_err(), "{bad}");
        }
        assert_eq!(encode("a b/ü"), "a%20b%2F%C3%BC");
    }
}
