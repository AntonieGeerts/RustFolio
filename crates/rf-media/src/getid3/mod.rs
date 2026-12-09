//! getID3-lite: a faithful port of the part of getID3 (bundled with WordPress in
//! `wp-includes/ID3`) that `wp_read_audio_metadata()` / `wp_read_video_metadata()` rely on.
//!
//! Ported formats: MPEG audio (mp1/mp2/mp3, including Xing/Info, VBRI and LAME tags, CBR/VBR
//! detection and bitrate histograms), ID3v2.2/2.3/2.4 and ID3v1 tags, RIFF/WAVE (including
//! `id3 ` chunks and MPEG audio in WAVE), FLAC, Ogg Vorbis / Opus and QuickTime/MP4 (audio +
//! video tracks, iTunes cover art). [`analyze`] returns `None` for every other format getID3
//! knows, so the caller can fall back to a cheaper guess.
//!
//! The getID3 `$info` array is modelled by [`Info`]: only keys that reach WordPress are kept,
//! and `audio` / `video` stay ordered maps so the stored metadata has PHP's key order.

mod flac;
mod mp3;
mod ogg;
mod quicktime;
mod riff;
mod tables;
mod tags;

use regex::bytes::Regex;
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::LazyLock;

pub(crate) use tags::{Id3v1, Id3v2, Picture};

// ---------------------------------------------------------------------------------------
// PHP numbers
// ---------------------------------------------------------------------------------------

/// A PHP number (`int` or `float`) with PHP arithmetic semantics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum N {
    I(i64),
    F(f64),
}

impl N {
    pub(crate) fn f(self) -> f64 {
        match self {
            N::I(i) => i as f64,
            N::F(f) => f,
        }
    }

    /// PHP truthiness of a number (`!empty()`).
    pub(crate) fn truthy(self) -> bool {
        self.f() != 0.0
    }

    pub(crate) fn add(self, o: N) -> N {
        match (self, o) {
            (N::I(a), N::I(b)) => a.checked_add(b).map(N::I).unwrap_or(N::F(a as f64 + b as f64)),
            _ => N::F(self.f() + o.f()),
        }
    }

    pub(crate) fn sub(self, o: N) -> N {
        match (self, o) {
            (N::I(a), N::I(b)) => a.checked_sub(b).map(N::I).unwrap_or(N::F(a as f64 - b as f64)),
            _ => N::F(self.f() - o.f()),
        }
    }

    pub(crate) fn mul(self, o: N) -> N {
        match (self, o) {
            (N::I(a), N::I(b)) => a.checked_mul(b).map(N::I).unwrap_or(N::F(a as f64 * b as f64)),
            _ => N::F(self.f() * o.f()),
        }
    }

    /// PHP `/`: `int / int` stays an `int` when the division is exact.
    pub(crate) fn div(self, o: N) -> N {
        match (self, o) {
            (N::I(a), N::I(b)) if b != 0 && a % b == 0 => N::I(a / b),
            _ => N::F(self.f() / o.f()),
        }
    }

    pub(crate) fn to_value(self) -> Value {
        match self {
            N::I(i) => json!(i),
            N::F(f) => serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null),
        }
    }

    pub(crate) fn from_value(v: &Value) -> Option<N> {
        match v {
            Value::Number(n) => n.as_i64().map(N::I).or_else(|| n.as_f64().map(N::F)),
            Value::Bool(b) => Some(N::I(*b as i64)),
            Value::String(s) => s.trim().parse::<i64>().ok().map(N::I).or_else(|| s.trim().parse::<f64>().ok().map(N::F)),
            _ => None,
        }
    }
}

/// PHP `(string) $float` for the integral values getID3 prints (`ceil()`/`round()` results).
pub(crate) fn php_num_str(n: N) -> String {
    match n {
        N::I(i) => i.to_string(),
        N::F(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
        N::F(f) => format!("{f}"),
    }
}

/// PHP `empty()` for a JSON value.
pub(crate) fn php_empty(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => !b,
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::String(s)) => s.is_empty() || s == "0",
        Some(Value::Array(a)) => a.is_empty(),
        Some(Value::Object(o)) => o.is_empty(),
    }
}

/// The numeric value of `$map[$key]` (`null` → `None`).
pub(crate) fn num(map: &Map<String, Value>, key: &str) -> Option<N> {
    map.get(key).and_then(N::from_value)
}

// ---------------------------------------------------------------------------------------
// File access
// ---------------------------------------------------------------------------------------

/// The file handle getID3 reads through (`fseek()` + `fread()`).
pub(crate) struct Src {
    f: RefCell<File>,
    pub(crate) len: i64,
}

impl Src {
    fn open(path: &str) -> Option<Src> {
        let f = File::open(path).ok()?;
        let len = f.metadata().ok()?.len() as i64;
        Some(Src { f: RefCell::new(f), len })
    }

    /// `fseek( $offset ); fread( $n )` — short (or empty) at the end of the file.
    pub(crate) fn read(&self, offset: i64, n: usize) -> Vec<u8> {
        if offset < 0 || offset >= self.len || n == 0 {
            return Vec::new();
        }
        let mut f = self.f.borrow_mut();
        if f.seek(SeekFrom::Start(offset as u64)).is_err() {
            return Vec::new();
        }
        let want = n.min((self.len - offset) as usize);
        let mut buf = vec![0u8; want];
        let mut got = 0;
        while got < want {
            match f.read(&mut buf[got..]) {
                Ok(0) | Err(_) => break,
                Ok(k) => got += k,
            }
        }
        buf.truncate(got);
        buf
    }
}

// ---------------------------------------------------------------------------------------
// Byte helpers (getid3_lib)
// ---------------------------------------------------------------------------------------

/// `substr( $s, $start, $len )` for non-negative arguments.
pub(crate) fn sub(s: &[u8], start: usize, len: usize) -> &[u8] {
    if start >= s.len() {
        return &[];
    }
    &s[start..(start + len).min(s.len())]
}

/// `substr( $s, $start )`.
pub(crate) fn tail(s: &[u8], start: usize) -> &[u8] {
    if start >= s.len() { &[] } else { &s[start..] }
}

/// `getid3_lib::BigEndian2Int( $s )`.
pub(crate) fn be(s: &[u8]) -> i64 {
    s.iter().fold(0i64, |acc, &b| acc.wrapping_shl(8) | b as i64)
}

/// `getid3_lib::BigEndian2Int( $s, true )` (synchsafe, 7 bits per byte).
pub(crate) fn be_synchsafe(s: &[u8]) -> i64 {
    s.iter().fold(0i64, |acc, &b| (acc << 7) | (b & 0x7F) as i64)
}

/// `getid3_lib::LittleEndian2Int( $s )`.
pub(crate) fn le(s: &[u8]) -> i64 {
    s.iter().rev().fold(0i64, |acc, &b| acc.wrapping_shl(8) | b as i64)
}

/// `strpos( $haystack, $needle, $offset )`.
pub(crate) fn strpos(h: &[u8], needle: &[u8], offset: usize) -> Option<usize> {
    if needle.is_empty() || offset > h.len() {
        return None;
    }
    h[offset..].windows(needle.len()).position(|w| w == needle).map(|p| p + offset)
}

/// ISO-8859-1 bytes → UTF-8.
pub(crate) fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// `getid3_lib::PlaytimeString( $seconds )`.
pub(crate) fn playtime_string(seconds: f64) -> String {
    let sign = if seconds < 0.0 { "-" } else { "" };
    let seconds = seconds.abs().round();
    let h = (seconds / 3600.0).floor() as i64;
    let m = ((seconds - 3600.0 * h as f64) / 60.0).floor() as i64;
    let s = (seconds - 3600.0 * h as f64 - 60.0 * m as f64).round() as i64;
    let mins = if h != 0 { format!("{m:02}") } else { m.to_string() };
    format!("{sign}{}{mins}:{s:02}", if h != 0 { format!("{h}:") } else { String::new() })
}

// ---------------------------------------------------------------------------------------
// The analysis result
// ---------------------------------------------------------------------------------------

/// The subset of getID3's `$info` array WordPress reads.
#[derive(Clone, Debug, Default)]
pub(crate) struct Info {
    pub(crate) filesize: i64,
    pub(crate) avdataoffset: i64,
    pub(crate) avdataend: i64,
    pub(crate) fileformat: String,
    pub(crate) mime_type: Option<String>,
    pub(crate) audio: Map<String, Value>,
    pub(crate) video: Map<String, Value>,
    pub(crate) bitrate: Option<N>,
    pub(crate) playtime_seconds: Option<N>,
    pub(crate) playtime_string: Option<String>,
    pub(crate) id3v2: Option<Id3v2>,
    pub(crate) id3v1: Option<Id3v1>,
    pub(crate) mpeg: Option<mp3::MpegAudio>,
    /// `$info['quicktime']['moov']['subatoms'][0]['creation_time_unix']`.
    pub(crate) quicktime_creation_time_unix: Option<i64>,
    /// `$info['comments']['picture']` (pictures found by HandleAllTags()).
    pub(crate) comments_picture: Vec<Picture>,
}

impl Info {
    /// A fresh `$info` array as `getID3::openfile()` leaves it.
    fn open(filesize: i64) -> Info {
        let mut audio = Map::new();
        audio.insert("dataformat".into(), json!(""));
        let mut video = Map::new();
        video.insert("dataformat".into(), json!(""));
        Info { filesize, avdataoffset: 0, avdataend: filesize, audio, video, ..Default::default() }
    }

    /// A test array such as `array( 'avdataend' => ..., 'avdataoffset' => ... )`.
    pub(crate) fn scratch(avdataoffset: i64, avdataend: i64) -> Info {
        Info { avdataoffset, avdataend, ..Default::default() }
    }

    pub(crate) fn aset(&mut self, key: &str, v: Value) {
        self.audio.insert(key.to_string(), v);
    }

    pub(crate) fn vset(&mut self, key: &str, v: Value) {
        self.video.insert(key.to_string(), v);
    }
}

/// getID3's file-format signatures (`GetFileFormatArray()`), in getID3's order.
static FORMATS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    let list: &[(&str, &str)] = &[
        ("ac3", r"^\x0B\x77"),
        ("adif", r"^ADIF"),
        ("aa", r"^.{4}\x57\x90\x75\x36"),
        ("adts", r"^\xFF[\xF0-\xF1\xF8-\xF9]"),
        ("au", r"^\.snd"),
        ("amr", r"^\x23\x21AMR\x0A"),
        ("avr", r"^2BIT"),
        ("bonk", r"^\x00(BONK|INFO|META| ID3)"),
        ("dsf", r"^DSD "),
        ("dss", r"^[\x02-\x08]ds[s2]"),
        ("dsdiff", r"^FRM8"),
        ("dts", r"^\x7F\xFE\x80\x01"),
        ("flac", r"^fLaC"),
        ("la", r"^LA0[2-4]"),
        ("lpac", r"^LPAC"),
        ("midi", r"^MThd"),
        ("mac", r"^MAC "),
        ("mod", r"^.{1080}(M\.K\.)"),
        ("it", r"^IMPM"),
        ("xm", r"^Extended Module"),
        ("s3m", r"^.{44}SCRM"),
        ("mpc", r"^(MPCK|MP\+)"),
        ("mp3", r"^\xFF[\xE2-\xE7\xF2-\xF7\xFA-\xFF][\x00-\x0B\x10-\x1B\x20-\x2B\x30-\x3B\x40-\x4B\x50-\x5B\x60-\x6B\x70-\x7B\x80-\x8B\x90-\x9B\xA0-\xAB\xB0-\xBB\xC0-\xCB\xD0-\xDB\xE0-\xEB\xF0-\xFB]"),
        ("ofr", r"^(\*RIFF|OFR)"),
        ("rkau", r"^RKA"),
        ("shn", r"^ajkg"),
        ("tak", r"^tBaK"),
        ("tta", r"^TTA"),
        ("voc", r"^Creative Voice File"),
        ("vqf", r"^TWIN"),
        ("wv", r"^wvpk"),
        ("asf", r"^\x30\x26\xB2\x75\x8E\x66\xCF\x11\xA6\xD9\x00\xAA\x00\x62\xCE\x6C"),
        ("bink", r"^(BIK|SMK)"),
        ("flv", r"^FLV[\x01]"),
        ("ivf", r"^DKIF"),
        ("matroska", r"^\x1A\x45\xDF\xA3"),
        ("mpeg", r"^\x00\x00\x01[\xB3\xBA]"),
        ("nsv", r"^NSV[sf]"),
        ("ogg", r"^OggS"),
        ("quicktime", r"^.{4}(cmov|free|ftyp|mdat|moov|pnot|skip|wide)"),
        ("riff", r"^(RIFF|SDSS|FORM)"),
        ("real", r"^\.(RMF|ra)"),
        ("swf", r"^(F|C)WS"),
        ("ts", r"^(\x47.{187}){10,}"),
        ("wtv", r"^\xB7\xD8\x00\x20\x37\x49\xDA\x11\xA6\x4E\x00\x07\xE9\x5E\xAD\x8D"),
        ("bmp", r"^BM"),
        ("gif", r"^GIF"),
        ("jpg", r"^\xFF\xD8\xFF"),
        ("pcd", r"^.{2048}PCD_IPI\x00"),
        ("png", r"^\x89\x50\x4E\x47\x0D\x0A\x1A\x0A"),
        ("svg", r#"(<!DOCTYPE svg PUBLIC |xmlns="http://www\.w3\.org/2000/svg")"#),
        ("tiff", r"^(II\x2A\x00|MM\x00\x2A)"),
        ("efax", r"^\xDC\xFE"),
        ("iso", r"^.{32769}CD001"),
        ("hpk", r"^BPUL"),
        ("rar", r"^Rar!"),
        ("szip", r"^SZ\x0A\x04"),
        ("tar", r"^.{100}[0-9\x20]{7}\x00[0-9\x20]{7}\x00[0-9\x20]{7}\x00[0-9\x20\x00]{12}[0-9\x20\x00]{12}"),
        ("gz", r"^\x1F\x8B\x08"),
        ("zip", r"^PK\x03\x04"),
        ("xz", r"^\xFD7zXZ\x00"),
        ("7zip", r"^7z\xBC\xAF\x27\x1C"),
        ("gpx", r"^<\?xml [^>]+>[\s]*<gpx "),
        ("par2", r"^PAR2\x00PKT"),
        ("pdf", r"^\x25PDF"),
        ("msoffice", r"^\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"),
        ("torrent", r"^(d8:announce|d7:comment)"),
    ];
    list.iter().filter_map(|(name, pat)| Regex::new(&format!("(?s-u){pat}")).ok().map(|r| (*name, r))).collect()
});

/// `getID3::GetFileFormat( $filedata, $filename )` → the format name.
fn get_file_format(data: &[u8], filename: &str) -> Option<&'static str> {
    for (name, re) in FORMATS.iter() {
        if re.is_match(data) {
            return Some(name);
        }
    }
    let lower = filename.to_ascii_lowercase();
    if [".mp1", ".mp2", ".mp3", ".mpa"].iter().any(|e| lower.ends_with(e)) {
        return Some("mp3");
    }
    None
}

/// `getID3::analyze( $filename )` for the formats ported here. `None` = a format getID3
/// handles with a module that is not ported (or a file that cannot be opened).
pub(crate) fn analyze(path: &str) -> Option<Info> {
    let src = Src::open(path)?;
    let mut info = Info::open(src.len);

    // Tags: id3v2, id3v1 (APE and Lyrics3 tags are not ported: bail out if one is present).
    if let Some(v2) = tags::id3v2_analyze(&src, 0) {
        info.avdataoffset = v2.headerlength + if v2.footer { 10 } else { 0 };
        info.id3v2 = Some(v2);
    }
    if let Some((v1, end)) = tags::id3v1_analyze(&src) {
        info.avdataend = end;
        info.id3v1 = Some(v1);
    }
    if tags::has_ape_or_lyrics3(&src) {
        return None;
    }
    if let Some(v2) = &info.id3v2 {
        info.avdataoffset = info.avdataoffset.max(v2.tag_offset_end);
    }
    if let Some(v1) = &info.id3v1 {
        info.avdataend = info.avdataend.min(v1.tag_offset_start);
    }

    let formattest = src.read(info.avdataoffset, 32774);
    let Some(format) = get_file_format(&formattest, path) else {
        // getID3 errors out ("unable to determine file format"): only the tags survive.
        cleanup(&mut info);
        return Some(info);
    };
    // The module's own return value is ignored by getID3::analyze(); `None` = not ported.
    match format {
        "mp3" => {
            info.mime_type = Some("audio/mpeg".into());
            mp3::analyze(&src, &mut info);
        }
        "riff" => {
            info.mime_type = Some("audio/wav".into());
            riff::analyze(&src, &mut info)?;
        }
        "flac" => {
            info.mime_type = Some("audio/flac".into());
            flac::analyze(&src, &mut info)?;
        }
        "quicktime" => {
            info.mime_type = Some("video/quicktime".into());
            quicktime::analyze(&src, &mut info)?;
        }
        "ogg" => {
            info.mime_type = Some("application/ogg".into());
            ogg::analyze(&src, &mut info)?;
        }
        _ => return None,
    }

    handle_all_tags(&mut info);
    channels_bitrate_playtime_calculations(&mut info);
    calculate_compression_ratio_video(&mut info);
    calculate_compression_ratio_audio(&mut info);
    cleanup(&mut info);
    Some(info)
}

/// `getID3::HandleAllTags()` — only the picture bookkeeping matters to WordPress.
///
/// `$info['comments']['picture']` follows HandleAllTags()' tag order: QuickTime pictures
/// (already collected by the module) come before ID3v2 ones, FLAC pictures after them.
fn handle_all_tags(info: &mut Info) {
    let module = std::mem::take(&mut info.comments_picture);
    let id3v2 = info.id3v2.as_ref().map(|v| v.comments_picture.clone()).unwrap_or_default();
    if info.fileformat == "flac" {
        info.comments_picture = id3v2;
        info.comments_picture.extend(module);
    } else {
        info.comments_picture = module;
        info.comments_picture.extend(id3v2);
    }
}

/// `getID3::ChannelsBitratePlaytimeCalculations()`.
fn channels_bitrate_playtime_calculations(info: &mut Info) {
    if php_empty(info.audio.get("channelmode")) && info.audio.get("channels").is_some_and(|v| !v.is_null()) {
        match num(&info.audio, "channels") {
            Some(c) if c.f() == 1.0 => info.aset("channelmode", json!("mono")),
            Some(c) if c.f() == 2.0 => info.aset("channelmode", json!("stereo")),
            _ => {}
        }
    }

    let mut combined = N::I(0);
    if let Some(b) = num(&info.audio, "bitrate") {
        combined = combined.add(b);
    }
    if let Some(b) = num(&info.video, "bitrate") {
        combined = combined.add(b);
    }
    if combined.f() > 0.0 && !info.bitrate.is_some_and(|b| b.truthy()) {
        info.bitrate = Some(combined);
    }

    let video_df = !php_empty(info.video.get("dataformat"));
    if video_df && !num(&info.video, "bitrate").is_some_and(|b| b.f() != 0.0) {
        let ab = num(&info.audio, "bitrate");
        if let (Some(ab), Some(b)) = (ab, info.bitrate)
            && ab.f() > 0.0
            && ab.f() == b.f()
            && let Some(pt) = info.playtime_seconds
            && pt.f() > 0.0
        {
            let br = N::F((N::I(info.avdataend - info.avdataoffset).mul(N::I(8)).div(pt)).f().round());
            info.bitrate = Some(br);
            info.vset("bitrate", br.sub(ab).to_value());
        }
    }

    if !info.playtime_seconds.is_some_and(|p| p.f() > 0.0)
        && let Some(b) = info.bitrate.filter(|b| b.truthy())
    {
        info.playtime_seconds = Some(N::I(info.avdataend - info.avdataoffset).mul(N::I(8)).div(b));
    }
    if info.bitrate.is_none()
        && let Some(p) = info.playtime_seconds.filter(|p| p.truthy())
    {
        info.bitrate = Some(N::I(info.avdataend - info.avdataoffset).mul(N::I(8)).div(p));
    }
    if let Some(b) = info.bitrate
        && php_empty(info.audio.get("bitrate"))
        && php_empty(info.video.get("bitrate"))
    {
        if info.audio.contains_key("dataformat") && php_empty(info.video.get("resolution_x")) {
            info.aset("bitrate", b.to_value());
        } else if info.video.contains_key("resolution_x") && php_empty(info.audio.get("dataformat")) {
            info.vset("bitrate", b.to_value());
        }
    }

    if let Some(p) = info.playtime_seconds.filter(|p| p.truthy())
        && info.playtime_string.as_deref().unwrap_or("").is_empty()
    {
        info.playtime_string = Some(playtime_string(p.f()));
    }
}

/// `getID3::CalculateCompressionRatioVideo()`.
fn calculate_compression_ratio_video(info: &mut Info) {
    let (Some(x), Some(y), Some(bps)) = (num(&info.video, "resolution_x"), num(&info.video, "resolution_y"), num(&info.video, "bits_per_sample")) else {
        return;
    };
    if !x.truthy() || !y.truthy() || !bps.truthy() {
        return;
    }
    let df = info.video.get("dataformat").and_then(Value::as_str).unwrap_or("").to_string();
    let (frame_rate, playtime, compressed) = match df.as_str() {
        "bmp" | "gif" | "jpeg" | "jpg" | "png" | "tiff" => (N::I(1), N::I(1), N::I(info.filesize).mul(N::I(8))),
        _ => {
            let Some(fr) = num(&info.video, "frame_rate").filter(|v| v.truthy()) else { return };
            let Some(pt) = info.playtime_seconds.filter(|v| v.truthy()) else { return };
            let Some(br) = num(&info.video, "bitrate").filter(|v| v.truthy()) else { return };
            (fr, pt, br)
        }
    };
    let _ = playtime;
    let uncompressed = x.mul(y).mul(bps).mul(frame_rate);
    let ratio = if uncompressed.truthy() { compressed.div(uncompressed) } else { N::I(1) };
    info.vset("compression_ratio", ratio.to_value());
}

/// `getID3::CalculateCompressionRatioAudio()`.
fn calculate_compression_ratio_audio(info: &mut Info) {
    let (Some(br), Some(ch), Some(sr)) = (num(&info.audio, "bitrate"), num(&info.audio, "channels"), num(&info.audio, "sample_rate")) else {
        return;
    };
    if !br.truthy() || !ch.truthy() || !sr.truthy() || !info.audio.get("sample_rate").is_some_and(Value::is_number) {
        return;
    }
    let bps = num(&info.audio, "bits_per_sample").filter(|b| b.truthy()).unwrap_or(N::I(16));
    info.aset("compression_ratio", br.div(ch.mul(sr).mul(bps)).to_value());
}

/// `getID3::CleanUp()` (the parts visible to WordPress).
fn cleanup(info: &mut Info) {
    for key in ["dataformat", "bits_per_sample", "encoder_options", "streams", "bitrate"] {
        if info.audio.contains_key(key) && php_empty(info.audio.get(key)) {
            info.audio.shift_remove(key);
        }
        if info.video.contains_key(key) && php_empty(info.video.get(key)) {
            info.video.shift_remove(key);
        }
    }
}

// ---------------------------------------------------------------------------------------
// WordPress side
// ---------------------------------------------------------------------------------------

/// `wp_get_media_creation_timestamp( $metadata )` for the ported formats.
fn wp_get_media_creation_timestamp(info: &Info) -> Option<i64> {
    match info.fileformat.as_str() {
        "quicktime" | "mp4" => info.quicktime_creation_time_unix,
        _ => None,
    }
}

/// `wp_add_id3_tag_data( $metadata, $data )`.
fn wp_add_id3_tag_data(ctx: &rf_core::Ctx, metadata: &mut Map<String, Value>, info: &Info) {
    let lists: Option<Vec<(String, String)>> = if let Some(v2) = info.id3v2.as_ref().filter(|v| !v.comments.is_empty()) {
        Some(v2.comments.iter().filter_map(|(k, l)| l.first().map(|v| (k.clone(), v.clone()))).collect())
    } else {
        info.id3v1.as_ref().filter(|v| !v.comments.is_empty()).map(|v1| v1.comments.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
    };
    for (key, value) in lists.unwrap_or_default() {
        if key == "length" {
            continue;
        }
        let mut v = rf_formatting::kses::wp_kses_post(ctx, &value);
        if key == "terms_of_use" && v.starts_with("yright notice.") {
            v = format!("Cop{v}");
        }
        metadata.insert(key, json!(v));
    }

    if let Some(v2) = info.id3v2.as_ref().filter(|v| !v.apic.is_empty()) {
        let image = &v2.apic[0];
        if image.has_data {
            metadata.insert(
                "image".into(),
                json!({"mime": image.image_mime, "width": image.image_width, "height": image.image_height}),
            );
        }
    } else if let Some(image) = info.comments_picture.first()
        && image.has_data
    {
        metadata.insert("image".into(), json!({"mime": image.image_mime}));
    }
}

/// The body of `wp_read_audio_metadata()` after `$id3->analyze()` (before the filter).
///
/// `image.data` (the embedded cover art) is not exposed: WordPress removes it before storing.
pub(crate) fn wp_audio_metadata(ctx: &rf_core::Ctx, info: &Info) -> Map<String, Value> {
    let mut metadata = Map::new();
    if !info.audio.is_empty() {
        metadata = info.audio.clone();
        metadata.shift_remove("streams");
    }
    if !info.fileformat.is_empty() {
        metadata.insert("fileformat".into(), json!(info.fileformat));
    }
    if info.filesize != 0 {
        metadata.insert("filesize".into(), json!(info.filesize));
    }
    if let Some(m) = info.mime_type.as_ref().filter(|m| !m.is_empty()) {
        metadata.insert("mime_type".into(), json!(m));
    }
    if let Some(p) = info.playtime_seconds.filter(|p| p.truthy()) {
        metadata.insert("length".into(), json!(p.f().round() as i64));
    }
    if let Some(s) = info.playtime_string.as_ref().filter(|s| !s.is_empty()) {
        metadata.insert("length_formatted".into(), json!(s));
    }
    if php_empty(metadata.get("created_timestamp"))
        && let Some(ts) = wp_get_media_creation_timestamp(info)
    {
        metadata.insert("created_timestamp".into(), json!(ts));
    }
    wp_add_id3_tag_data(ctx, &mut metadata, info);
    metadata
}

/// The body of `wp_read_video_metadata()` after `$id3->analyze()` (before the filter).
pub(crate) fn wp_video_metadata(ctx: &rf_core::Ctx, info: &Info) -> Map<String, Value> {
    let mut metadata = Map::new();
    let v = &info.video;
    if let Some(l) = v.get("lossless") {
        metadata.insert("lossless".into(), l.clone());
    }
    if let Some(b) = num(v, "bitrate").filter(|b| b.truthy()) {
        metadata.insert("bitrate".into(), json!(b.f() as i64));
    }
    if !php_empty(v.get("bitrate_mode")) {
        metadata.insert("bitrate_mode".into(), v["bitrate_mode"].clone());
    }
    if info.filesize != 0 {
        metadata.insert("filesize".into(), json!(info.filesize));
    }
    if let Some(m) = info.mime_type.as_ref().filter(|m| !m.is_empty()) {
        metadata.insert("mime_type".into(), json!(m));
    }
    if let Some(p) = info.playtime_seconds.filter(|p| p.truthy()) {
        metadata.insert("length".into(), json!(p.f().round() as i64));
    }
    if let Some(s) = info.playtime_string.as_ref().filter(|s| !s.is_empty()) {
        metadata.insert("length_formatted".into(), json!(s));
    }
    if let Some(x) = num(v, "resolution_x").filter(|b| b.truthy()) {
        metadata.insert("width".into(), json!(x.f() as i64));
    }
    if let Some(y) = num(v, "resolution_y").filter(|b| b.truthy()) {
        metadata.insert("height".into(), json!(y.f() as i64));
    }
    if !info.fileformat.is_empty() {
        metadata.insert("fileformat".into(), json!(info.fileformat));
    }
    for key in ["dataformat", "encoder", "codec"] {
        if !php_empty(v.get(key)) {
            metadata.insert(key.into(), v[key].clone());
        }
    }
    if !info.audio.is_empty() {
        let mut audio = info.audio.clone();
        audio.shift_remove("streams");
        metadata.insert("audio".into(), Value::Object(audio));
    }
    if php_empty(metadata.get("created_timestamp"))
        && let Some(ts) = wp_get_media_creation_timestamp(info)
    {
        metadata.insert("created_timestamp".into(), json!(ts));
    }
    wp_add_id3_tag_data(ctx, &mut metadata, info);
    metadata
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn php_division_and_playtime() {
        assert_eq!(N::I(705600).div(N::I(705600)), N::I(1));
        assert!(matches!(N::I(1).div(N::I(3)), N::F(_)));
        assert_eq!(playtime_string(2.4), "0:02");
        assert_eq!(playtime_string(3725.0), "1:02:05");
        assert_eq!(php_num_str(N::F(128.0)), "128");
        // getID3's 68 formats minus 'cue' (empty pattern: never auto-detected).
        assert_eq!(FORMATS.len(), 67);
    }
}
