//! `finfo_file( finfo_open( FILEINFO_MIME_TYPE ), $file )` — a libmagic emulation for the
//! file types WordPress cares about in `wp_check_filetype_and_ext()` and
//! `wp_get_image_mime()`.
//!
//! PHP bundles libmagic (file 5.4x). The rules below reproduce its answers for images,
//! documents (PDF, OLE2 Office, OOXML with libmagic's "third local header" heuristic,
//! OpenDocument/EPUB `mimetype` entries), archives, audio/video containers and text
//! (HTML/XML/SVG/JSON/CSV/iCalendar/vCard/WebVTT/RTF/plain), and fall back to
//! `application/octet-stream` for unknown binary data and `application/x-empty` for empty
//! files — the values PHP's finfo returns for the same inputs.

use crate::imagesize::{image_type_to_mime_type, imagetype, php_getimagetype};

/// `finfo_file()` with `FILEINFO_MIME_TYPE` — `None` when the file cannot be read.
pub fn finfo_file(path: &str) -> Option<String> {
    let data = std::fs::read(path).ok()?;
    Some(finfo_buffer(&data))
}

/// `finfo_buffer()` with `FILEINFO_MIME_TYPE`.
pub fn finfo_buffer(data: &[u8]) -> String {
    if data.is_empty() {
        return "application/x-empty".into();
    }
    if let Some(m) = binary_magic(data) {
        return m.to_string();
    }
    text_magic(data).unwrap_or_else(|| "application/octet-stream".into())
}

fn starts(data: &[u8], sig: &[u8]) -> bool {
    data.starts_with(sig)
}

fn at(data: &[u8], off: usize, sig: &[u8]) -> bool {
    data.get(off..off + sig.len()) == Some(sig)
}

fn le32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn le16(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}

fn find(hay: &[u8], needle: &[u8], from: usize, limit: usize) -> Option<usize> {
    let end = (from + limit + needle.len()).min(hay.len());
    if from >= end {
        return None;
    }
    hay[from..end].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

fn binary_magic(data: &[u8]) -> Option<&'static str> {
    // Images (libmagic agrees with getimagesize for these).
    let t = php_getimagetype(data);
    match t {
        imagetype::GIF | imagetype::JPEG | imagetype::PNG | imagetype::BMP | imagetype::WEBP => {
            return Some(image_type_to_mime_type(t));
        }
        imagetype::TIFF_II | imagetype::TIFF_MM => return Some("image/tiff"),
        imagetype::ICO => return Some("image/vnd.microsoft.icon"),
        imagetype::AVIF => return Some("image/avif"),
        _ => {}
    }
    if starts(data, b"8BPS\x00\x01") && data.len() >= 26 && data[14..26].iter().any(|&b| b != 0) {
        return Some("image/vnd.adobe.photoshop");
    }
    if starts(data, b"%PDF-") {
        return Some("application/pdf");
    }
    if starts(data, b"PK\x03\x04") {
        return Some(zip_magic(data));
    }
    if starts(data, b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        return Some(ole_magic(data));
    }
    if starts(data, b"\x1f\x8b") {
        return Some("application/gzip");
    }
    if starts(data, b"7z\xbc\xaf\x27\x1c") {
        return Some("application/x-7z-compressed");
    }
    if starts(data, b"Rar!\x1a\x07") {
        return Some("application/x-rar");
    }
    if starts(data, b"BZh") && data.get(3).is_some_and(|c| (b'1'..=b'9').contains(c)) {
        return Some("application/x-bzip2");
    }
    if starts(data, b"\xfd7zXZ\x00") {
        return Some("application/x-xz");
    }
    if at(data, 257, b"ustar") {
        return Some("application/x-tar");
    }
    if starts(data, b"MZ") {
        return Some("application/x-dosexec");
    }
    if starts(data, b"\x7fELF") {
        return Some("application/x-executable");
    }
    if starts(data, b"{\\rtf") {
        return Some("text/rtf");
    }
    // ISO base media (MP4, QuickTime, 3GPP, HEIF ...).
    if at(data, 4, b"ftyp")
        && let Some(m) = ftyp_magic(data) {
            return Some(m);
        }
    if starts(data, b"RIFF") && data.len() >= 12 {
        match &data[8..12] {
            b"WAVE" => return Some("audio/x-wav"),
            b"AVI " => return Some("video/x-msvideo"),
            _ => {}
        }
    }
    if starts(data, b"OggS") {
        return Some(ogg_magic(data));
    }
    if starts(data, b"fLaC") {
        return Some("audio/flac");
    }
    if starts(data, b"\x1a\x45\xdf\xa3") {
        if find(data, b"webm", 4, 4096).is_some() {
            return Some("video/webm");
        }
        if find(data, b"matroska", 4, 4096).is_some() {
            return Some("video/x-matroska");
        }
        return Some("application/octet-stream");
    }
    if starts(data, b"FLV\x01") {
        return Some("video/x-flv");
    }
    if starts(data, b"\x00\x00\x01\xba") || starts(data, b"\x00\x00\x01\xb3") {
        return Some("video/mpeg");
    }
    if starts(data, b"\x30\x26\xb2\x75\x8e\x66\xcf\x11") {
        return Some("video/x-ms-asf");
    }
    if starts(data, b"ID3") {
        // ID3v2 tag followed by audio: libmagic says audio/mpeg when the tag header is sane.
        if data.len() >= 10 && data[3] < 0xff && data[4] < 0xff {
            let size = (u32::from(data[6] & 0x7f) << 21)
                | (u32::from(data[7] & 0x7f) << 14)
                | (u32::from(data[8] & 0x7f) << 7)
                | u32::from(data[9] & 0x7f);
            let after = 10 + size as usize;
            if data.get(after) == Some(&0xff) && data.get(after + 1).is_some_and(|b| b & 0xe0 == 0xe0) {
                return Some("audio/mpeg");
            }
        }
        return None;
    }
    if data.len() >= 2 && data[0] == 0xff && (data[1] & 0xfe) == 0xfa {
        return Some("audio/mpeg");
    }
    if data.len() >= 2 && data[0] == 0xff && (data[1] & 0xf6) == 0xf0 {
        return Some("audio/x-hx-aac-adts");
    }
    if starts(data, b"#!AMR") {
        return Some("audio/amr");
    }
    if starts(data, b"wOFF") {
        return Some("font/woff");
    }
    if starts(data, b"wOF2") {
        return Some("font/woff2");
    }
    if starts(data, b"\x00\x01\x00\x00\x00") {
        return Some("font/sfnt");
    }
    if starts(data, b"OTTO") {
        return Some("font/sfnt");
    }
    if starts(data, b"P6\n") || starts(data, b"P6 ") {
        return Some("image/x-portable-pixmap");
    }
    None
}

/// `ftyp` brand → MIME type (Magdir/animation, Magdir/images).
fn ftyp_magic(data: &[u8]) -> Option<&'static str> {
    let brand = data.get(8..12)?;
    Some(match brand {
        b"qt  " => "video/quicktime",
        b"M4A " | b"M4B " | b"M4P " => "audio/x-m4a",
        b"M4V " | b"M4VH" | b"M4VP" => "video/x-m4v",
        b"avif" | b"avis" => "image/avif",
        b"heic" | b"heix" => "image/heic",
        b"hevc" | b"hevx" => "image/heic-sequence",
        b"mif1" => "image/heif",
        b"msf1" => "image/heif-sequence",
        b"jp2 " => "image/jp2",
        b"crx " => "image/x-canon-cr3",
        b"F4V " => "video/mp4",
        _ if brand.starts_with(b"3gp") || brand.starts_with(b"3ge") || brand.starts_with(b"3gg") => "video/3gpp",
        _ if brand.starts_with(b"3g2") => "video/3gpp2",
        _ if brand.starts_with(b"mp4")
            || brand.starts_with(b"iso")
            || brand.starts_with(b"avc")
            || brand.starts_with(b"mmp4")
            || brand == b"MSNV"
            || brand == b"dash"
            || brand == b"NDAS" =>
        {
            "video/mp4"
        }
        _ => return None,
    })
}

fn ogg_magic(data: &[u8]) -> &'static str {
    let head = &data[..data.len().min(256)];
    if find(head, b"\x80theora", 0, 256).is_some() || find(head, b"\x01video", 0, 256).is_some() {
        return "video/ogg";
    }
    if find(head, b"OpusHead", 0, 256).is_some() {
        return "audio/ogg";
    }
    if find(head, b"\x01vorbis", 0, 256).is_some() || find(head, b"Speex", 0, 256).is_some() || find(head, b"\x7fFLAC", 0, 256).is_some() {
        return "audio/ogg";
    }
    "application/ogg"
}

/// Zip archives: OOXML (libmagic's msooxml heuristic), OpenDocument / EPUB `mimetype`
/// entries, otherwise `application/zip`.
fn zip_magic(data: &[u8]) -> &'static str {
    // First entry's name at 0x1E (length at 26).
    let name_len = le16(data, 26).unwrap_or(0) as usize;
    let name = data.get(30..30 + name_len).unwrap_or(b"");
    if name == b"mimetype" {
        let extra = le16(data, 28).unwrap_or(0) as usize;
        let content = data.get(30 + name_len + extra..).unwrap_or(b"");
        const ODF: &[(&[u8], &str)] = &[
            (b"application/vnd.oasis.opendocument.text-template", "application/vnd.oasis.opendocument.text-template"),
            (b"application/vnd.oasis.opendocument.text-master", "application/vnd.oasis.opendocument.text-master"),
            (b"application/vnd.oasis.opendocument.text-web", "application/vnd.oasis.opendocument.text-web"),
            (b"application/vnd.oasis.opendocument.text", "application/vnd.oasis.opendocument.text"),
            (b"application/vnd.oasis.opendocument.graphics-template", "application/vnd.oasis.opendocument.graphics-template"),
            (b"application/vnd.oasis.opendocument.graphics", "application/vnd.oasis.opendocument.graphics"),
            (b"application/vnd.oasis.opendocument.presentation-template", "application/vnd.oasis.opendocument.presentation-template"),
            (b"application/vnd.oasis.opendocument.presentation", "application/vnd.oasis.opendocument.presentation"),
            (b"application/vnd.oasis.opendocument.spreadsheet-template", "application/vnd.oasis.opendocument.spreadsheet-template"),
            (b"application/vnd.oasis.opendocument.spreadsheet", "application/vnd.oasis.opendocument.spreadsheet"),
            (b"application/vnd.oasis.opendocument.chart-template", "application/vnd.oasis.opendocument.chart-template"),
            (b"application/vnd.oasis.opendocument.chart", "application/vnd.oasis.opendocument.chart"),
            (b"application/vnd.oasis.opendocument.formula-template", "application/vnd.oasis.opendocument.formula-template"),
            (b"application/vnd.oasis.opendocument.formula", "application/vnd.oasis.opendocument.formula"),
            (b"application/vnd.oasis.opendocument.database", "application/vnd.oasis.opendocument.database"),
            (b"application/vnd.oasis.opendocument.image-template", "application/vnd.oasis.opendocument.image-template"),
            (b"application/vnd.oasis.opendocument.image", "application/vnd.oasis.opendocument.image"),
            (b"application/epub+zip", "application/epub+zip"),
            (b"application/vnd.sun.xml.writer", "application/vnd.sun.xml.writer"),
            (b"application/x-krita", "application/x-krita"),
        ];
        for (sig, mime) in ODF {
            if content.starts_with(sig) {
                return mime;
            }
        }
    }
    let is_ooxml_first = find(name, b"[Content_Types].xml", 0, name.len()).is_some() || find(name, b"_rels/.rels", 0, name.len()).is_some();
    if is_ooxml_first {
        let comp = le32(data, 18).unwrap_or(0) as usize;
        let start = comp + 49;
        if let Some(h2) = find(data, b"PK\x03\x04", start, 6000) {
            let after2 = h2 + 4 + 26;
            if let Some(h3) = find(data, b"PK\x03\x04", after2, 6000) {
                let n3 = h3 + 30;
                if let Some(m) = msooxml(data.get(n3..).unwrap_or(b"")) {
                    return m;
                }
                if let Some(h4) = find(data, b"PK\x03\x04", n3, 6000)
                    && let Some(m) = msooxml(data.get(h4 + 30..).unwrap_or(b"")) {
                        return m;
                    }
                return "application/vnd.openxmlformats-officedocument";
            }
        }
    }
    "application/zip"
}

fn msooxml(name: &[u8]) -> Option<&'static str> {
    if name.starts_with(b"word/") {
        Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
    } else if name.starts_with(b"ppt/") {
        Some("application/vnd.openxmlformats-officedocument.presentationml.presentation")
    } else if name.starts_with(b"xl/") {
        Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    } else if name.starts_with(b"visio/") {
        Some("application/vnd.ms-visio.drawing.main+xml")
    } else if name.starts_with(b"AppxManifest.xml") {
        Some("application/vnd.ms-appx")
    } else {
        None
    }
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// OLE2 compound documents: the directory entry names identify the Office application.
fn ole_magic(data: &[u8]) -> &'static str {
    let has = |s: &str| {
        let n = utf16(s);
        data.windows(n.len()).any(|w| w == n.as_slice())
    };
    if has("WordDocument") {
        "application/msword"
    } else if has("Workbook") || has("Book") {
        "application/vnd.ms-excel"
    } else if has("PowerPoint Document") {
        "application/vnd.ms-powerpoint"
    } else if has("VisioDocument") {
        "application/vnd.visio"
    } else if has("__substg1.0_") {
        "application/vnd.ms-outlook"
    } else if data.len() <= 512 || data[512..].iter().all(|&b| b == 0) {
        "application/x-ole-storage"
    } else {
        "application/CDFV2"
    }
}

/// libmagic's text classification (`ascmagic`): plain ASCII / UTF-8 / ISO-8859 text.
fn looks_like_text(data: &[u8]) -> bool {
    // NUL bytes or C0 controls other than \t \n \v \f \r \x1b \x07 \x08 mean binary.
    let ok_ctrl = |b: u8| matches!(b, 0x07..=0x0d | 0x1b);
    if data.iter().any(|&b| b < 0x20 && !ok_ctrl(b)) {
        return false;
    }
    if std::str::from_utf8(data).is_ok() {
        return true;
    }
    // ISO-8859: 0x80..0x9f are not text in libmagic's tables.
    !data.iter().any(|&b| (0x80..0xa0).contains(&b) || b == 0x7f)
}

fn text_magic(data: &[u8]) -> Option<String> {
    let probe = &data[..data.len().min(1 << 20)];
    if !looks_like_text(probe) {
        return None;
    }
    let s = String::from_utf8_lossy(probe);
    let trimmed = s.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    let lower: String = trimmed.chars().take(1024).collect::<String>().to_ascii_lowercase();
    if lower.starts_with("<?xml") {
        if lower.contains("<svg") {
            return Some("image/svg+xml".into());
        }
        return Some("text/xml".into());
    }
    if lower.starts_with("<svg") {
        return Some("image/svg+xml".into());
    }
    const HTML: &[&str] = &[
        "<!doctype html", "<html", "<head", "<body", "<title", "<script", "<style", "<table", "<h1", "<p>", "<p ", "<div", "<a ",
        "<br", "<!--", "<iframe", "<font", "<b>", "<img",
    ];
    if HTML.iter().any(|t| lower.starts_with(t)) {
        if lower.starts_with("<!--") && !lower.contains("<html") {
            return Some("text/plain".into());
        }
        return Some("text/html".into());
    }
    if trimmed.starts_with("BEGIN:VCALENDAR") {
        return Some("text/calendar".into());
    }
    if trimmed.starts_with("BEGIN:VCARD") {
        return Some("text/vcard".into());
    }
    if trimmed.starts_with("WEBVTT") {
        return Some("text/vtt".into());
    }
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_slice::<serde_json::Value>(probe).is_ok()
    {
        return Some("application/json".into());
    }
    if is_csv(probe) {
        return Some("text/csv".into());
    }
    Some("text/plain".into())
}

/// libmagic `is_csv.c`: consistent comma counts over at least three lines.
fn is_csv(data: &[u8]) -> bool {
    const CSV_LINES: usize = 10;
    let (mut nf, mut tf, mut nl) = (0usize, 0usize, 0usize);
    let mut i = 0;
    while i < data.len() {
        let c = data[i];
        i += 1;
        match c {
            b'"' => {
                // eatquote: skip to the closing quote ("" escapes).
                let mut quote = false;
                while i < data.len() {
                    let d = data[i];
                    i += 1;
                    if d != b'"' {
                        if quote {
                            i -= 1;
                            break;
                        }
                        continue;
                    }
                    if quote {
                        quote = false;
                        continue;
                    }
                    quote = true;
                }
            }
            b',' => nf += 1,
            b'\n' => {
                nl += 1;
                if nl == CSV_LINES {
                    return tf != 0 && tf == nf;
                }
                if tf == 0 {
                    if nf == 0 {
                        return false;
                    }
                    tf = nf;
                } else if tf != nf {
                    return false;
                }
                nf = 0;
            }
            _ => {}
        }
    }
    tf != 0 && nl > 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples() {
        let cases: &[(&[u8], &str)] = &[
            (b"hello world\n", "text/plain"),
            (b"a,b,c\n1,2,3\n", "text/plain"),
            (b"name,age,city\nbob,3,x\nann,4,y\njoe,5,z\n", "text/csv"),
            (b"{\\rtf1\\ansi hello}", "text/rtf"),
            (b"%PDF-1.4\n", "application/pdf"),
            (b"<html><body>x</body></html>", "text/html"),
            (b"<!DOCTYPE html>\n<p>x</p>", "text/html"),
            (b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"></svg>", "image/svg+xml"),
            (b"<?xml version=\"1.0\"?><root/>", "text/xml"),
            (b"{\"a\":1}", "application/json"),
            (b"WEBVTT\n\n00:00.000 --> 00:01.000\nhi\n", "text/vtt"),
            (b"BEGIN:VCALENDAR\nVERSION:2.0\nEND:VCALENDAR\n", "text/calendar"),
            (b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom", "video/mp4"),
            (b"\x00\x00\x00\x18ftypM4A \x00\x00\x00\x00M4A mp42", "audio/x-m4a"),
            (b"\x00\x00\x00\x14ftypqt  \x00\x00\x00\x00qt  ", "video/quicktime"),
            (b"RIFF\x24\x00\x00\x00WAVEfmt ", "audio/x-wav"),
            (b"\xff\xfb\x90\x64\x00\x00", "audio/mpeg"),
            (b"FLV\x01\x05\x00\x00\x00\x09", "video/x-flv"),
            (b"caf\xe9 latin1\n", "text/plain"),
            (b"x\x00y\x01\x02\x03", "application/octet-stream"),
            (b"", "application/x-empty"),
        ];
        for (data, mime) in cases {
            assert_eq!(finfo_buffer(data), *mime, "{:?}", String::from_utf8_lossy(data));
        }
    }
}
