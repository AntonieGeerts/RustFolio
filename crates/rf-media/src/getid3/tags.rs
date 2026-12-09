//! `module.tag.id3v2.php` and `module.tag.id3v1.php` (the frames that feed `comments`).

use super::{Src, be, be_synchsafe, latin1, strpos, sub, tables, tail};
use indexmap::IndexMap;
use regex::bytes::Regex;
use std::sync::LazyLock;

/// An attached picture (`APIC` / `PIC` frame) as WordPress reads it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Picture {
    pub(crate) has_data: bool,
    /// `null` when the frame's picture data could not be located.
    pub(crate) image_mime: Option<String>,
    pub(crate) image_width: Option<i64>,
    pub(crate) image_height: Option<i64>,
}

/// `$info['id3v2']`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Id3v2 {
    pub(crate) majorversion: u8,
    pub(crate) headerlength: i64,
    pub(crate) tag_offset_start: i64,
    pub(crate) tag_offset_end: i64,
    pub(crate) footer: bool,
    /// `$info['id3v2']['comments']` (each list in insertion order; `picture` excluded).
    pub(crate) comments: IndexMap<String, Vec<String>>,
    /// `$info['id3v2']['APIC']`.
    pub(crate) apic: Vec<Picture>,
    /// `$info['id3v2']['comments']['picture']` (moved to `$info['comments']` by HandleAllTags).
    pub(crate) comments_picture: Vec<Picture>,
}

/// `$info['id3v1']`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Id3v1 {
    pub(crate) tag_offset_start: i64,
    /// `$info['id3v1']['comments']` (one value per key).
    pub(crate) comments: IndexMap<String, String>,
}

/// `getid3_id3v2::DeUnsynchronise()`.
fn de_unsynchronise(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        out.push(data[i]);
        if data[i] == 0xFF && data.get(i + 1) == Some(&0x00) {
            i += 1;
        }
        i += 1;
    }
    out
}

/// `getid3_id3v2::IsValidID3v2FrameName()` (an unanchored `preg_match()`).
fn is_valid_frame_name(name: &[u8], major: u8) -> bool {
    let n = match major {
        2 => 3,
        3 | 4 => 4,
        _ => return false,
    };
    name.windows(n).any(|w| w[0].is_ascii_uppercase() && w[1..].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
}

/// `getid3_id3v2::ID3v22iTunesBrokenFrameName()`.
fn itunes_broken_frame_name(name: &[u8]) -> Option<&'static str> {
    if name.len() != 4 || !(name[3] == b' ' || name[3] == 0) {
        return None;
    }
    Some(match &name[..3] {
        b"BUF" => "RBUF",
        b"CNT" => "PCNT",
        b"COM" => "COMM",
        b"CRA" => "AENC",
        b"EQU" => "EQUA",
        b"ETC" => "ETCO",
        b"GEO" => "GEOB",
        b"IPL" => "IPLS",
        b"LNK" => "LINK",
        b"MCI" => "MCDI",
        b"MLL" => "MLLT",
        b"PIC" => "APIC",
        b"POP" => "POPM",
        b"REV" => "RVRB",
        b"RVA" => "RVAD",
        b"SLT" => "SYLT",
        b"STC" => "SYTC",
        b"TAL" => "TALB",
        b"TBP" => "TBPM",
        b"TCM" => "TCOM",
        b"TCO" => "TCON",
        b"TCP" => "TCMP",
        b"TCR" => "TCOP",
        b"TDA" => "TDAT",
        b"TDY" => "TDLY",
        b"TEN" => "TENC",
        b"TFT" => "TFLT",
        b"TIM" => "TIME",
        b"TKE" => "TKEY",
        b"TLA" => "TLAN",
        b"TLE" => "TLEN",
        b"TMT" => "TMED",
        b"TOA" => "TOPE",
        b"TOF" => "TOFN",
        b"TOL" => "TOLY",
        b"TOR" => "TORY",
        b"TOT" => "TOAL",
        b"TP1" => "TPE1",
        b"TP2" => "TPE2",
        b"TP3" => "TPE3",
        b"TP4" => "TPE4",
        b"TPA" => "TPOS",
        b"TPB" => "TPUB",
        b"TRC" => "TSRC",
        b"TRD" => "TRDA",
        b"TRK" => "TRCK",
        b"TS2" => "TSO2",
        b"TSA" => "TSOA",
        b"TSC" => "TSOC",
        b"TSI" => "TSIZ",
        b"TSP" => "TSOP",
        b"TSS" => "TSSE",
        b"TST" => "TSOT",
        b"TT1" => "TIT1",
        b"TT2" => "TIT2",
        b"TT3" => "TIT3",
        b"TXT" => "TEXT",
        b"TXX" => "TXXX",
        b"TYE" => "TYER",
        b"UFI" => "UFID",
        b"ULT" => "USLT",
        b"WAF" => "WOAF",
        b"WAR" => "WOAR",
        b"WAS" => "WOAS",
        b"WCM" => "WCOM",
        b"WCP" => "WCOP",
        b"WPB" => "WPUB",
        b"WXX" => "WXXX",
        _ => return None,
    })
}

/// `TextEncodingTerminatorLookup()`.
fn terminator(enc: u8) -> &'static [u8] {
    match enc {
        1 | 2 | 255 => b"\x00\x00",
        _ => b"\x00",
    }
}

/// `TextEncodingNameLookup()`.
fn encoding_name(enc: u8) -> &'static str {
    match enc {
        1 => "UTF-16",
        2 | 255 => "UTF-16BE",
        3 => "UTF-8",
        _ => "ISO-8859-1",
    }
}

/// `RemoveStringTerminator()`.
fn remove_terminator<'a>(s: &'a [u8], term: &[u8]) -> &'a [u8] {
    if s.ends_with(term) { &s[..s.len() - term.len()] } else { s }
}

/// `MakeUTF16emptyStringEmpty()`.
fn utf16_empty(s: &[u8]) -> &[u8] {
    if matches!(s, b"\x00" | b"\x00\x00" | b"\xFF\xFE" | b"\xFE\xFF") { &[] } else { s }
}

/// PHP truthiness of a string.
fn truthy(s: &[u8]) -> bool {
    !s.is_empty() && s != b"0"
}

fn utf16_decode(units: impl Iterator<Item = u16>) -> String {
    char::decode_utf16(units).map(|c| c.unwrap_or('?')).collect()
}

/// `getid3_lib::iconv_fallback( $in, 'UTF-8', $s )` (the `mb_convert_encoding()` branch).
fn iconv(enc: &str, s: &[u8]) -> String {
    let converted = match enc {
        "UTF-8" => return String::from_utf8_lossy(s).into_owned(),
        "ISO-8859-1" => latin1(s),
        "UTF-16" => {
            let mut b = s.to_vec();
            if !(b.starts_with(b"\xFE\xFF") || b.starts_with(b"\xFF\xFE")) {
                b.splice(0..0, [0xFF, 0xFE]);
            }
            if b.len() == 2 {
                return String::new();
            }
            let le = b.starts_with(b"\xFF\xFE");
            let body = &b[2..];
            let mut out = utf16_decode(body.chunks(2).filter(|c| c.len() == 2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }));
            if body.len() % 2 == 1 {
                out.push('?');
            }
            out
        }
        "UTF-16BE" => {
            let mut out = utf16_decode(s.chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])));
            if s.len() % 2 == 1 {
                out.push('?');
            }
            out
        }
        _ => latin1(s),
    };
    if converted.is_empty() || converted == "0" { String::from_utf8_lossy(s).into_owned() } else { converted }
}

/// PHP `trim()` with the default character list.
fn php_trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}

fn php_trim_bytes(s: &[u8]) -> &[u8] {
    let is_ws = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0 | 0x0B);
    let start = s.iter().position(|c| !is_ws(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|c| !is_ws(c)).map(|p| p + 1).unwrap_or(start);
    &s[start..end.max(start)]
}

/// The `strpos()` used to find a text terminator (a missing one behaves like offset 0).
fn term_pos(data: &[u8], term: &[u8], from: usize) -> usize {
    let mut pos = strpos(data, term, from).unwrap_or(0);
    if data.get(pos + term.len()) == Some(&0) {
        pos += 1;
    }
    pos
}

/// `substr( $data, $start, $end - $start )` (empty when the range is inverted).
fn range(data: &[u8], start: usize, end: usize) -> &[u8] {
    if end <= start { &[] } else { sub(data, start, end - start) }
}

/// `getid3_id3v2::Analyze()` for a tag starting at `start`.
pub(crate) fn id3v2_analyze(src: &Src, start: i64) -> Option<Id3v2> {
    let header = src.read(start, 10);
    if header.len() != 10 || &header[..3] != b"ID3" {
        return None;
    }
    let mut major = header[3];
    if major > 4 {
        return None;
    }
    let flags = header[5];
    let unsynch = flags & 0x80 != 0;
    let exthead = major >= 3 && flags & 0x40 != 0;
    let isfooter = major == 4 && flags & 0x10 != 0;

    let mut tag = Id3v2 { majorversion: major, ..Default::default() };
    tag.headerlength = be_synchsafe(&header[6..10]) + 10;
    tag.tag_offset_start = start;
    tag.tag_offset_end = start + tag.headerlength;

    let mut sizeofframes = tag.headerlength - 10;
    if isfooter {
        sizeofframes -= 10;
    }
    if sizeofframes > 0 {
        let mut framedata = src.read(start + 10, sizeofframes as usize);
        if unsynch && major <= 3 {
            framedata = de_unsynchronise(&framedata);
        }
        let mut fd: &[u8] = &framedata;

        if exthead {
            let mut off = 0usize;
            if major == 3 {
                off += 4;
                let flag_raw = be(sub(fd, off, 2));
                off += 2;
                let padding_size = be(sub(fd, off, 4)) as usize;
                off += 4;
                if flag_raw & 0x8000 != 0 {
                    off += 4;
                }
                off += padding_size;
            } else {
                off += 4;
                let flag_bytes = be(sub(fd, off, 1)) as usize;
                off += 1;
                let flag_raw = be(sub(fd, off, flag_bytes));
                off += flag_bytes;
                if flag_raw & 0x40 != 0 {
                    off += 1;
                }
                if flag_raw & 0x20 != 0 {
                    let len = be(sub(fd, off, 1)) as usize;
                    off += 1 + len;
                }
                if flag_raw & 0x10 != 0 {
                    off += 2;
                }
            }
            fd = tail(fd, off);
        }

        while !fd.is_empty() {
            let hlen = if major == 2 { 6 } else { 10 };
            if fd.len() <= hlen {
                break; // padding
            }
            let (mut name, size, frame_flags): (Vec<u8>, usize, u16);
            if major == 2 {
                let fh = &fd[..6];
                name = fh[..3].to_vec();
                size = be(&fh[3..6]) as usize;
                frame_flags = 0;
                fd = &fd[6..];
            } else {
                let fh = fd[..10].to_vec();
                fd = &fd[10..];
                name = fh[..4].to_vec();
                let mut s = if major == 3 { be(&fh[4..8]) } else { be_synchsafe(&fh[4..8]) } as usize;
                if s < fd.len() + 4 {
                    let next = sub(fd, s, 4);
                    let mp3ext = matches!(&name[..], b"\x00MP3" | b"\x00\x00MP" | b" MP3" | b"MP3e");
                    if !is_valid_frame_name(next, major) && !mp3ext && major == 4 {
                        let raw = be(&fh[4..8]) as usize;
                        if is_valid_frame_name(sub(fd, raw, 4), 3) {
                            major = 3;
                            s = raw;
                        }
                    }
                }
                size = s;
                frame_flags = be(&fh[8..10]) as u16;
            }
            if (major == 2 && name == b"\x00\x00\x00") || name == b"\x00\x00\x00\x00" {
                break; // padding
            }
            if let Some(fixed) = itunes_broken_frame_name(&name) {
                name = fixed.as_bytes().to_vec();
            }
            if size <= fd.len() && is_valid_frame_name(&name, major) {
                parse_frame(&mut tag, major, &String::from_utf8_lossy(&name), frame_flags, &fd[..size], size);
                fd = &fd[size..];
            } else if size <= fd.len() && is_valid_frame_name(sub(fd, size, 4), major) {
                fd = &fd[size..];
            } else {
                break;
            }
        }
    }

    if isfooter {
        let footer = src.read(start + 10 + sizeofframes, 10);
        if footer.starts_with(b"3DI") {
            tag.footer = true;
        }
    }

    // Post-processing of genre / track_number / year.
    if let Some(genres) = tag.comments.get("genre").cloned() {
        let mut out: Vec<String> = Vec::new();
        for g in genres {
            for x in parse_genre_string(major, &g) {
                if !out.contains(&x) {
                    out.push(x);
                }
            }
        }
        tag.comments.insert("genre".into(), out);
    }
    if let Some(tracks) = tag.comments.get("track_number").cloned() {
        let mut new_tracks = Vec::new();
        for t in tracks {
            if let Some((a, b)) = t.split_once('/') {
                new_tracks.push(a.to_string());
                let b = b.split('/').next().unwrap_or("").to_string();
                tag.comments.entry("totaltracks".into()).or_default().push(b);
            } else {
                new_tracks.push(t);
            }
        }
        tag.comments.insert("track_number".into(), new_tracks);
    }
    static YEAR: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^([0-9]{4})").unwrap());
    if !tag.comments.contains_key("year")
        && let Some(rt) = tag.comments.get("recording_time").and_then(|l| l.first())
        && !rt.is_empty()
        && rt != "0"
        && let Some(c) = YEAR.captures(php_trim(rt))
    {
        let y = c[1].to_string();
        tag.comments.insert("year".into(), vec![y]);
    }
    tag.majorversion = major;
    Some(tag)
}

/// `getid3_id3v2::ParseID3v2GenreString()`.
fn parse_genre_string(major: u8, genre: &str) -> Vec<String> {
    let mut s = genre.to_string();
    if major == 3 && !s.contains('\0') {
        if s.contains('/') {
            s = s.replace('/', "\0");
            for legit in ["Pop/Funk", "Cut-up/DJ", "RnB/Swing", "Funk / Soul"] {
                let needle = legit.replace('/', "\0");
                s = str_ireplace(&s, &needle, legit);
            }
        }
        if s.contains(';') {
            s = s.replace(';', "\0");
        }
    }
    static PAREN: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\(([0-9]{1,3})\)").unwrap());
    static NUMERIC: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[0-9]{1,3}$").unwrap());
    if !s.contains('\0') {
        s = PAREN.replace_all(&s, "${1}\0").into_owned();
    }
    let mut out = Vec::new();
    for el in s.split('\0') {
        let el = php_trim(el);
        if el.is_empty() || el == "0" {
            continue;
        }
        if NUMERIC.is_match(el) {
            out.push(el.parse::<u32>().ok().and_then(tables::genre_name).unwrap_or("").to_string());
        } else {
            out.push(el.replace("((", "("));
        }
    }
    out
}

/// PHP `str_ireplace()` for ASCII needles.
fn str_ireplace(s: &str, needle: &str, rep: &str) -> String {
    if needle.is_empty() {
        return s.to_string();
    }
    let lower = s.to_ascii_lowercase();
    let ln = needle.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    while let Some(p) = lower[i..].find(&ln) {
        out.push_str(&s[i..i + p]);
        out.push_str(rep);
        i += p + ln.len();
    }
    out.push_str(&s[i..]);
    out
}

/// `getid3_id3v2::ParseID3v2Frame()` for the frames that reach `comments` / `APIC`.
fn parse_frame(tag: &mut Id3v2, major: u8, name: &str, flags: u16, raw: &[u8], datalength: usize) {
    let short = tables::frame_name_short(name);
    let mut data = raw.to_vec();
    if major == 4 {
        if flags & 0x0002 != 0 {
            data = de_unsynchronise(&data);
        }
        if flags & 0x0001 != 0 {
            data = tail(&data, 4).to_vec();
        }
    }
    // Compressed frames (zlib) are left as they are, like getID3 without gzuncompress().
    if datalength == 0 {
        return;
    }
    let d = &data[..];
    let invalid_enc = |enc: u8| (major <= 3 && enc > 1) || (major == 4 && enc > 3);
    let push = |tag: &mut Id3v2, key: &str, v: String| tag.comments.entry(key.to_string()).or_default().push(v);

    let is = |v3: &str, v2: &str| if major >= 3 { name == v3 } else { name == v2 };
    if is("UFID", "UFI") {
    } else if is("TXXX", "TXX") {
        let enc = d.first().copied().unwrap_or(0);
        let term: &[u8] = if invalid_enc(enc) { b"\x00" } else { terminator(enc) };
        let tp = term_pos(d, term, 1);
        let _description = php_trim(&iconv(encoding_name(enc), utf16_empty(range(d, 1, tp)))).to_string();
        let value = remove_terminator(tail(d, tp + term.len()), term);
        if !short.is_empty() && truthy(value) {
            let v = php_trim(&iconv(encoding_name(enc), value)).to_string();
            push(tag, short, v);
        }
    } else if name.starts_with('T') {
        let enc = d.first().copied().unwrap_or(0);
        let value = remove_terminator(tail(d, 1), terminator(enc));
        let enc_name = encoding_name(enc);
        if !short.is_empty() && truthy(value) {
            let ws = if enc_name.starts_with("UTF-16") { 2 } else { 1 };
            let zero = vec![0u8; ws];
            let mut elements = Vec::new();
            let mut start = 0usize;
            let mut i = 0usize;
            while i < value.len() {
                if sub(value, i, ws) == &zero[..] {
                    elements.push(range(value, start, i));
                    start = i + ws;
                }
                i += ws;
            }
            elements.push(range(value, start, i.max(start)));
            for el in elements {
                let s = iconv(enc_name, el);
                if !s.is_empty() && s != "0" {
                    push(tag, short, s);
                }
            }
        }
    } else if is("WXXX", "WXX") {
        let enc = d.first().copied().unwrap_or(0);
        let term: &[u8] = if invalid_enc(enc) { b"\x00" } else { terminator(enc) };
        let tp = term_pos(d, term, 1);
        let url = tail(d, tp + term.len());
        if !short.is_empty() && truthy(url) {
            push(tag, short, latin1(url));
        }
    } else if name.starts_with('W') {
        let url = php_trim_bytes(d);
        if !short.is_empty() && truthy(url) {
            push(tag, short, latin1(url));
        }
    } else if is("USLT", "ULT") {
        let enc = d.first().copied().unwrap_or(0);
        let term: &[u8] = if invalid_enc(enc) { b"\x00" } else { terminator(enc) };
        if d.len() >= 4 + term.len() {
            let tp = term_pos(d, term, 4);
            let text = remove_terminator(tail(d, tp + term.len()), term);
            if !short.is_empty() && truthy(text) {
                push(tag, short, iconv(encoding_name(enc), text));
            }
        }
    } else if is("COMM", "COM") {
        if d.len() < 5 {
            return;
        }
        let enc = d[0];
        let term: &[u8] = if invalid_enc(enc) { b"\x00" } else { terminator(enc) };
        let tp = term_pos(d, term, 4);
        let text = remove_terminator(tail(d, tp + term.len()), term);
        if !short.is_empty() && truthy(text) {
            push(tag, short, iconv(encoding_name(enc), text));
        }
    } else if is("APIC", "PIC") {
        let enc = d.first().copied().unwrap_or(0);
        let term: &[u8] = if invalid_enc(enc) { b"\x00" } else { terminator(enc) };
        let mut off = 1usize;
        if major == 2 && d.len() > off {
            if sub(d, off, 3).eq_ignore_ascii_case(b"ima") {
                off = strpos(d, b"\x00", off).unwrap_or(0) + 1;
            } else {
                off += 3;
            }
        }
        if major > 2 && d.len() > off {
            off = strpos(d, b"\x00", off).unwrap_or(0) + 1;
        }
        off += 1; // picture type
        // A truncated frame keeps its raw data and gets no `image_mime` key.
        let mut pic = Picture { has_data: truthy(d), ..Default::default() };
        if off < datalength {
            pic.image_mime = Some(String::new());
            let tp = term_pos(d, term, off);
            let image = tail(d, tp + term.len());
            if let Some(size) = crate::imagesize::getimagesize_bytes(image, None)
                && (1..=3).contains(&size.image_type)
            {
                pic.image_mime = Some(crate::imagesize::image_type_to_mime_type(size.image_type).to_string());
                pic.image_width = (size.width != 0).then_some(size.width);
                pic.image_height = (size.height != 0).then_some(size.height);
            }
            pic.has_data = truthy(image);
            if !short.is_empty() && pic.has_data {
                tag.comments_picture.push(pic.clone());
            }
        }
        if name == "APIC" {
            tag.apic.push(pic);
        }
    }
}

/// `getid3_id3v1::Analyze()` → the tag and the new `avdataend`.
pub(crate) fn id3v1_analyze(src: &Src) -> Option<(Id3v1, i64)> {
    let size = src.len;
    if size < 128 {
        return None;
    }
    let (pre, tag) = if size < 256 { (Vec::new(), src.read(size - 128, 128)) } else { (src.read(size - 256, 128), src.read(size - 128, 128)) };
    if tag.len() != 128 || &tag[..3] != b"TAG" {
        return None;
    }
    let mut avdataend = size - 128;
    let cut = |s: &[u8]| -> String {
        let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        php_trim(&latin1(&s[..end])).to_string()
    };
    let mut comments: IndexMap<String, String> = IndexMap::new();
    comments.insert("title".into(), cut(&tag[3..33]));
    comments.insert("artist".into(), cut(&tag[33..63]));
    comments.insert("album".into(), cut(&tag[63..93]));
    comments.insert("year".into(), cut(&tag[93..97]));
    let mut comment = tag[97..127].to_vec();
    let genreid = tag[127] as u32;
    comments.insert("comment".into(), String::new());
    comments.insert("genreid".into(), genreid.to_string());
    if tag[125] == 0 && tag[126] != 0 {
        comments.insert("track_number".into(), comment[29].to_string());
        comment.truncate(28);
    }
    comments.insert("comment".into(), cut(&comment));
    let genre = tables::genre_name(genreid);
    if genre.is_some() {
        comments.shift_remove("genreid");
    }
    if let Some(g) = genre.filter(|g| *g != "Unknown") {
        comments.insert("genre".into(), g.to_string());
    }
    if pre.starts_with(b"TAG") && sub(&pre, 96, 8) != b"APETAGEX" && sub(&pre, 119, 6) != b"LYRICS" {
        avdataend -= 128;
    }
    Some((Id3v1 { tag_offset_start: size - 128, comments }, avdataend))
}

/// Whether an APE tag or a Lyrics3 tag (not ported) ends the file.
pub(crate) fn has_ape_or_lyrics3(src: &Src) -> bool {
    static LYRICS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u)LYRICS(200|END)").unwrap());
    let size = src.len;
    let end = if size >= 128 && src.read(size - 128, 3) == b"TAG" { size - 128 } else { size };
    end >= 32 && (src.read(end - 32, 8) == b"APETAGEX" || LYRICS.is_match(&src.read(end - 9, 9)))
}
