//! Removes hidden data (location, camera, edit history) from JPEG, PNG and WebP files without touching
//! the pixels. Anything that doesn't parse cleanly is returned as `None` so the caller can decide.

pub fn strip(data: &[u8]) -> Option<Vec<u8>> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(data)
    } else if data.starts_with(&[0xFF, 0xD8]) {
        jpeg(data)
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        webp(data)
    } else {
        None
    }
}

fn png(d: &[u8]) -> Option<Vec<u8>> {
    let mut out = d[..8].to_vec();
    let mut at = 8;
    while at < d.len() {
        let len = u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize;
        let end = at.checked_add(12)?.checked_add(len)?;
        let chunk = d.get(at..end)?;
        let kind = &chunk[4..8];
        if !matches!(kind, b"eXIf" | b"tEXt" | b"zTXt" | b"iTXt" | b"tIME") {
            out.extend_from_slice(chunk);
        }
        // Data hidden after the end of the image is dropped too.
        if kind == b"IEND" {
            return Some(out);
        }
        at = end;
    }
    None
}

fn jpeg(d: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0xFF, 0xD8];
    let mut at = 2;
    loop {
        if *d.get(at)? != 0xFF {
            return None;
        }
        let kind = *d.get(at + 1)?;
        if kind == 0xFF {
            at += 1;
            continue;
        }
        let len = u16::from_be_bytes(d.get(at + 2..at + 4)?.try_into().ok()?) as usize;
        let seg = d.get(at..at + 2 + len)?;
        match kind {
            // Start of the picture itself: keep it as it is, but nothing that was added behind it.
            0xDA => {
                out.extend_from_slice(&d[at..end(d, at + 2 + len)]);
                return Some(out);
            }
            // Keep only the rotation, or phone photos would turn sideways.
            0xE1 => {
                if let Some(o) = orientation(seg.get(4..)?).filter(|o| (2..=8).contains(o)) {
                    out.extend_from_slice(&[0xFF, 0xE1, 0, 34]);
                    out.extend_from_slice(b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0");
                    out.extend_from_slice(&[o as u8, 0, 0, 0, 0, 0, 0]);
                }
            }
            0xED | 0xFE => {}
            _ => out.extend_from_slice(seg),
        }
        at += 2 + len;
    }
}

/// Just past the end marker, or the whole file when there is none.
fn end(d: &[u8], mut at: usize) -> usize {
    while let Some(&[a, b]) = d.get(at..at + 2) {
        at += match (a, b) {
            (0xFF, 0xD9) => return at + 2,
            (0xFF, 0x00 | 0xD0..=0xD7) => 2,
            (0xFF, 0xFF) => 1,
            // Tables between the passes of a progressive picture.
            (0xFF, _) => match d.get(at + 2..at + 4) {
                Some(n) => 2 + u16::from_be_bytes([n[0], n[1]]) as usize,
                None => break,
            },
            _ => 1,
        };
    }
    d.len()
}

fn webp(d: &[u8]) -> Option<Vec<u8>> {
    let size = |o: usize| Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?) as usize);
    let d = d.get(..size(4)?.checked_add(8)?)?;
    let mut out = d[..12].to_vec();
    let mut at = 12;
    while at < d.len() {
        let len = size(at + 4)?;
        let mut part = d.get(at..at.checked_add(8)?.checked_add(len)?)?.to_vec();
        match &part[..4] {
            b"EXIF" | b"XMP " => part.clear(),
            // The header says which parts follow.
            b"VP8X" => *part.get_mut(8)? &= !0x0C,
            _ => {}
        }
        if part.len() % 2 == 1 {
            part.push(0);
        }
        out.extend(part);
        at += 8 + len + len % 2;
    }
    let total = (out.len() as u32 - 8).to_le_bytes();
    out[4..8].copy_from_slice(&total);
    Some(out)
}

fn orientation(exif: &[u8]) -> Option<u16> {
    let t = exif.strip_prefix(b"Exif\0\0")?;
    let big = t.starts_with(b"MM");
    let u16_at = |o: usize| {
        let b = t.get(o..o.checked_add(2)?)?.try_into().ok()?;
        Some(if big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    };
    let b: [u8; 4] = t.get(4..8)?.try_into().ok()?;
    let ifd = (if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) }) as usize;
    (0..u16_at(ifd)? as usize)
        .map(|i| ifd + 2 + i * 12)
        .find(|&e| u16_at(e) == Some(0x0112))
        .and_then(|e| u16_at(e + 8))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [&(data.len() as u32).to_be_bytes()[..], kind, data, &[0; 4]].concat()
    }
    #[test]
    fn png_text_is_removed() {
        let sig = b"\x89PNG\r\n\x1a\n".to_vec();
        let (ihdr, text, end) = (chunk(b"IHDR", &[1; 13]), chunk(b"tEXt", b"secret"), chunk(b"IEND", b""));
        let dirty = [sig.clone(), ihdr.clone(), text, end.clone(), b"tail".to_vec()].concat();
        assert_eq!(strip(&dirty).unwrap(), [sig, ihdr, end].concat());
    }
    #[test]
    fn jpeg_keeps_only_rotation() {
        let seg = |k: u8, d: &[u8]| [&[0xFF, k][..], &(d.len() as u16 + 2).to_be_bytes(), d].concat();
        let exif = b"Exif\0\0II*\0\x08\0\0\0\x02\0\x0f\x01\x02\0\x04\0\0\0CAM\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let scan = [seg(0xDA, &[0]), vec![1, 2, 3, 0xFF, 0xD9]].concat();
        let dirty = [vec![0xFF, 0xD8], seg(0xE1, exif), seg(0xFE, b"note"), scan.clone()].concat();
        let clean = strip(&dirty).unwrap();
        assert!(!clean.windows(3).any(|w| w == b"CAM") && !clean.windows(4).any(|w| w == b"note"));
        assert!(clean.ends_with(&scan));
        assert_eq!(strip(&[&dirty[..], b"a video"].concat()).unwrap(), clean);
        // Our own rotation block must parse again, with a correct length.
        assert_eq!(orientation(&clean[6..]), Some(6));
        assert_eq!(strip(&clean).unwrap(), clean);
    }
    #[test]
    fn webp_details_are_removed() {
        let part = |k: &[u8; 4], d: &[u8]| [k, &(d.len() as u32).to_le_bytes()[..], d, &vec![0; d.len() % 2]].concat();
        let file = |parts: &[Vec<u8>]| [&b"RIFF"[..], &(parts.concat().len() as u32 + 4).to_le_bytes(), b"WEBP", &parts.concat()].concat();
        let head = |flags: u8| part(b"VP8X", &[flags, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
        let px = part(b"VP8L", &[1, 2, 3]);
        let dirty = file(&[head(0x1C), px.clone(), part(b"EXIF", b"place"), part(b"XMP ", b"who")]);
        assert_eq!(strip(&dirty).unwrap(), file(&[head(0x10), px]));
        assert!(strip(&dirty[..dirty.len() - 3]).is_none());
    }
    #[test]
    fn broken_files_do_not_panic() {
        for d in [&b"\x89PNG\r\n\x1a\n\xFF\xFF\xFF\xFFIHDR"[..], &[0xFF, 0xD8, 0xFF, 0xE1, 0, 0], &[0xFF, 0xD8], b"GIF89a"] {
            assert!(strip(d).is_none());
        }
    }
}
