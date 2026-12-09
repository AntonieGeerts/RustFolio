//! `module.audio.mp3.php` (`getid3_mp3`).

use super::{Info, N, Src, be, num, php_empty, php_num_str, sub};
use indexmap::IndexMap;
use serde_json::{Value, json};

/// `getid3_mp3::$mp3_valid_check_frames`.
const VALID_CHECK_FRAMES: usize = 50;

/// `MPEGaudioHeaderDecode()`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Raw {
    synch: u32,
    version: u8,
    layer: u8,
    protection: u8,
    bitrate: u8,
    sample_rate: u8,
    padding: u8,
    channelmode: u8,
    modeextension: u8,
    emphasis: u8,
}

/// An MPEG bitrate: a number or `'free'`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Br {
    Free,
    N(N),
}

impl Br {
    fn n(self) -> N {
        match self {
            Br::Free => N::I(0),
            Br::N(n) => n,
        }
    }
}

/// `$info['mpeg']['audio']['LAME']`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lame {
    long_version: Option<Vec<u8>>,
    short_version: Vec<u8>,
    /// The LAME tag (LAME >= 3.90) was decoded.
    tagged: bool,
    vbr_quality: i64,
    raw_vbr_method: i64,
    vbr_method: &'static str,
    lowpass_frequency: i64,
    nogap_prev: bool,
    nogap_next: bool,
    ath_type: i64,
    raw_abrbitrate_minbitrate: i64,
    bitrate_abr: Option<i64>,
    bitrate_min: Option<i64>,
    raw_noise_shaping: i64,
    raw_stereo_mode: i64,
    raw_source_sample_freq: i64,
    preset_used_id: i64,
    preset_used: String,
}

/// `$info['mpeg']['audio']`.
#[derive(Clone, Debug, Default)]
pub(crate) struct MpegAudio {
    raw: Raw,
    version: &'static str,
    layer: u8,
    channelmode: &'static str,
    channels: i64,
    sample_rate: i64,
    padding: bool,
    bitrate: Option<Br>,
    framelength: Option<i64>,
    bitrate_mode: Option<String>,
    vbr_method: Option<&'static str>,
    vbr_frames: Option<i64>,
    vbr_bytes: Option<i64>,
    vbr_quality: Option<i64>,
    vbr_bitrate: Option<N>,
    lame: Option<Lame>,
}

impl MpegAudio {
    /// `$info['mpeg']['audio']['layer']`.
    pub(crate) fn layer(&self) -> u8 {
        self.layer
    }

    /// `$info['mpeg']['audio']['sample_rate']`.
    pub(crate) fn sample_rate(&self) -> i64 {
        self.sample_rate
    }

    /// `$info['mpeg']['audio']['channels']`.
    pub(crate) fn channels(&self) -> i64 {
        self.channels
    }

    /// `$info['mpeg']['audio']['bitrate']` (`None` = unset, `Some(Br::Free)` = `'free'`).
    pub(crate) fn bitrate(&self) -> Option<Br> {
        self.bitrate
    }

    /// `$info['mpeg']['audio']['bitrate']` as a PHP value (`'free'` stays a string).
    pub(crate) fn bitrate_value(&self) -> Value {
        match self.bitrate {
            Some(Br::N(n)) => n.to_value(),
            Some(Br::Free) => json!("free"),
            None => Value::Null,
        }
    }

    /// `strtolower( $info['mpeg']['audio']['bitrate_mode'] )`.
    pub(crate) fn bitrate_mode_lower(&self) -> String {
        self.bitrate_mode.as_deref().unwrap_or("").to_lowercase()
    }

    /// `$info['mpeg']['audio']['LAME']['short_version']`.
    pub(crate) fn lame_short_version(&self) -> Option<&[u8]> {
        self.lame.as_ref().map(|l| l.short_version.as_slice())
    }
}

const VERSIONS: [Option<&str>; 4] = [Some("2.5"), None, Some("2"), Some("1")];
const LAYERS: [Option<u8>; 4] = [None, Some(3), Some(2), Some(1)];
const CHANNEL_MODES: [&str; 4] = ["stereo", "joint stereo", "dual channel", "mono"];

/// `MPEGaudioBitrateArray()[ $version ][ $layer ][ $index ]`.
fn bitrate_lookup(version: &str, layer: u8, index: u8) -> Option<Br> {
    const V1: [[i64; 15]; 3] = [
        [0, 32000, 64000, 96000, 128000, 160000, 192000, 224000, 256000, 288000, 320000, 352000, 384000, 416000, 448000],
        [0, 32000, 48000, 56000, 64000, 80000, 96000, 112000, 128000, 160000, 192000, 224000, 256000, 320000, 384000],
        [0, 32000, 40000, 48000, 56000, 64000, 80000, 96000, 112000, 128000, 160000, 192000, 224000, 256000, 320000],
    ];
    const V2: [[i64; 15]; 2] = [
        [0, 32000, 48000, 56000, 64000, 80000, 96000, 112000, 128000, 144000, 160000, 176000, 192000, 224000, 256000],
        [0, 8000, 16000, 24000, 32000, 40000, 48000, 56000, 64000, 80000, 96000, 112000, 128000, 144000, 160000],
    ];
    if index > 14 || !(1..=3).contains(&layer) {
        return None;
    }
    let v = match version {
        "1" => V1[layer as usize - 1][index as usize],
        "2" | "2.5" => V2[if layer == 1 { 0 } else { 1 }][index as usize],
        _ => return None,
    };
    Some(if index == 0 { Br::Free } else { Br::N(N::I(v)) })
}

/// `MPEGaudioFrequencyArray()[ $version ][ $index ]`.
fn frequency_lookup(version: &str, index: u8) -> Option<i64> {
    let row: [i64; 3] = match version {
        "1" => [44100, 48000, 32000],
        "2" => [22050, 24000, 16000],
        "2.5" => [11025, 12000, 8000],
        _ => return None,
    };
    row.get(index as usize).copied()
}

/// `MPEGaudioHeaderDecode()`.
fn header_decode(h: &[u8]) -> Option<Raw> {
    if h.len() != 4 {
        return None;
    }
    Some(Raw {
        synch: ((be(&h[0..2]) as u32) & 0xFFE0) >> 4,
        version: (h[1] & 0x18) >> 3,
        layer: (h[1] & 0x06) >> 1,
        protection: h[1] & 0x01,
        bitrate: (h[2] & 0xF0) >> 4,
        sample_rate: (h[2] & 0x0C) >> 2,
        padding: (h[2] & 0x02) >> 1,
        channelmode: (h[3] & 0xC0) >> 6,
        modeextension: (h[3] & 0x30) >> 4,
        emphasis: h[3] & 0x03,
    })
}

/// `MPEGaudioHeaderValid( $raw, false, false )`.
fn header_valid(raw: &Raw) -> bool {
    if raw.synch & 0x0FFE != 0x0FFE {
        return false;
    }
    let Some(version) = VERSIONS[raw.version as usize] else { return false };
    let Some(layer) = LAYERS[raw.layer as usize] else { return false };
    bitrate_lookup(version, layer, raw.bitrate).is_some() && frequency_lookup(version, raw.sample_rate).is_some()
}

/// `MPEGaudioHeaderBytesValid( $head4 )`.
pub(crate) fn header_bytes_valid(h: &[u8]) -> bool {
    header_decode(h).is_some_and(|r| header_valid(&r))
}

/// `MPEGaudioFrameLength()` (`Some(0)` stands for `false`).
fn frame_length(bitrate: Br, version: &str, layer: u8, padding: bool, samplerate: i64) -> i64 {
    let Br::N(bitrate) = bitrate else { return 0 };
    let (coef, slot) = match (version, layer) {
        ("1", 1) => (48, 4),
        ("1", _) => (144, 1),
        (_, 1) => (24, 4),
        (_, 2) => (144, 1),
        _ => (72, 1),
    };
    if samplerate <= 0 {
        return 0;
    }
    let fl = (coef as f64 * bitrate.f()) / samplerate as f64;
    let mut fl = (fl / slot as f64).floor() * slot as f64;
    if padding {
        fl += slot as f64;
    }
    fl as i64
}

/// `XingVBRidOffset()`.
fn xing_vbr_id_offset(version: &str, channelmode: &str) -> usize {
    match (version, channelmode) {
        ("1", "mono") => 0x15,
        ("1", _) => 0x24,
        ("2", "mono") => 0x0D,
        _ => 0x15,
    }
}

/// `ClosestStandardMP3Bitrate()`.
fn closest_standard_bitrate(bit_rate: N) -> N {
    const STANDARD: [i64; 17] = [320000, 256000, 224000, 192000, 160000, 128000, 112000, 96000, 80000, 64000, 56000, 48000, 40000, 32000, 24000, 16000, 8000];
    let round = ((bit_rate.f() / 1000.0).round() * 1000.0) as i64;
    if round == 0 {
        return N::I(0);
    }
    if round > 320000 {
        let digits = php_num_str(bit_rate).len() as i32;
        let factor = 10f64.powi(digits - 2);
        return N::F((bit_rate.f() / factor).round() * factor);
    }
    let mut best = 320000;
    for s in STANDARD {
        if round as f64 >= s as f64 + (best - s) as f64 / 2.0 {
            break;
        }
        best = s;
    }
    N::I(best)
}

/// `LAMEvbrMethodLookup()`.
fn lame_vbr_method(id: i64) -> &'static str {
    match id {
        0x00 => "unknown",
        0x01 => "cbr",
        0x02 => "abr",
        0x03 => "vbr-old / vbr-rh",
        0x04 => "vbr-new / vbr-mtrh",
        0x05 => "vbr-mt",
        0x06 => "vbr (full vbr method 4)",
        0x08 => "cbr (constant bitrate 2 pass)",
        0x09 => "abr (2 pass)",
        0x0F => "reserved",
        _ => "",
    }
}

/// `LAMEpresetUsedLookup()`.
fn lame_preset_used(lame: &Lame) -> String {
    let id = lame.preset_used_id;
    let fast = if lame.raw_vbr_method == 4 { "fast " } else { "" };
    match id {
        0 => String::new(),
        1000 | 470 => "--r3mix".into(),
        1001 => "--alt-preset standard".into(),
        1002 => "--alt-preset extreme".into(),
        1003 => "--alt-preset insane".into(),
        1004 => "--alt-preset fast standard".into(),
        1005 => "--alt-preset fast extreme".into(),
        1006 => "--alt-preset medium".into(),
        1007 => "--alt-preset fast medium".into(),
        1010 => "--preset portable".into(),
        1015 | 430 => "--preset radio".into(),
        320 => "--preset insane".into(),
        410 => "-V9".into(),
        420 => "-V8".into(),
        440 => "-V6".into(),
        450 => format!("--preset {fast}portable"),
        460 => format!("--preset {fast}medium"),
        480 => format!("--preset {fast}standard"),
        490 => "-V1".into(),
        500 => format!("--preset {fast}extreme"),
        8..=320 if lame.vbr_method == "cbr" => format!("--alt-preset cbr {id}"),
        8..=320 => format!("--alt-preset {id}"),
        _ => format!("new/unknown preset: {id} - report to info@getid3.org"),
    }
}

fn byte(hs: &[u8], i: usize) -> i64 {
    be(sub(hs, i, 1))
}

/// `decodeMPEGaudioHeader( $offset, $info, $recursivesearch, $ScanAsCBR, $FastMPEGheaderScan )`.
fn decode(src: &Src, offset: i64, info: &mut Info, mut recursive: bool, scan_as_cbr: bool, fast: bool) -> bool {
    let hs = src.read(offset, 226);
    let Some(raw) = header_decode(sub(&hs, 0, 4)).filter(header_valid) else {
        return false;
    };
    let m = info.mpeg.get_or_insert_with(Default::default);
    m.raw = raw;
    if !fast {
        m.version = VERSIONS[raw.version as usize].unwrap_or("");
        m.layer = LAYERS[raw.layer as usize].unwrap_or(0);
        m.channelmode = CHANNEL_MODES[raw.channelmode as usize];
        m.channels = if m.channelmode == "mono" { 1 } else { 2 };
        m.sample_rate = frequency_lookup(m.version, raw.sample_rate).unwrap_or(0);
        let (ch, sr) = (m.channels, m.sample_rate);
        info.aset("channels", json!(ch));
        info.aset("sample_rate", json!(sr));
    }
    let m = info.mpeg.as_mut().expect("set above");
    m.padding = raw.padding != 0;
    let bitrate = bitrate_lookup(m.version, m.layer, raw.bitrate).unwrap_or(Br::N(N::I(0)));
    m.bitrate = Some(bitrate);
    if bitrate == Br::Free && offset == info.avdataoffset {
        recursive = false;
    }
    let (version, layer, channelmode, padding) = (m.version, m.layer, m.channelmode, m.padding);

    if !fast && layer == 2 {
        info.aset("dataformat", json!("mp2"));
        let ok = match channelmode {
            "mono" => bitrate == Br::Free || bitrate.n().f() <= 192000.0,
            _ => bitrate == Br::Free || bitrate.n().f() == 64000.0 || bitrate.n().f() >= 96000.0,
        };
        if !ok {
            return false;
        }
    }

    let sample_rate = num(&info.audio, "sample_rate").unwrap_or(N::I(0));
    if sample_rate.f() > 0.0 {
        let fl = frame_length(bitrate, version, layer, padding, sample_rate.f() as i64);
        info.mpeg.as_mut().expect("set").framelength = Some(fl);
    }

    let mut next = offset + 1;
    if let Br::N(b) = bitrate {
        info.aset("bitrate", b.to_value());
        match info.mpeg.as_ref().and_then(|m| m.framelength) {
            Some(fl) => next = offset + fl,
            None => return false,
        }
    }

    let mut expected_bytes: i64 = 0;
    if sub(&hs, 36, 4) == b"VBRI" {
        let m = info.mpeg.as_mut().expect("set");
        m.bitrate_mode = Some("vbr".into());
        m.vbr_method = Some("Fraunhofer");
        m.vbr_quality = Some(be(sub(&hs, 36 + 8, 2)));
        m.vbr_bytes = Some(be(sub(&hs, 36 + 10, 4)));
        m.vbr_frames = Some(be(sub(&hs, 36 + 14, 4)));
        expected_bytes = m.vbr_bytes.unwrap_or(0);
        info.aset("codec", json!("Fraunhofer"));
    } else {
        let vo = xing_vbr_id_offset(version, channelmode);
        let id = sub(&hs, vo, 4);
        if id == b"Xing" || id == b"Info" {
            let flags = be(sub(&hs, vo + 4, 4));
            let m = info.mpeg.as_mut().expect("set");
            m.bitrate_mode = Some("vbr".into());
            m.vbr_method = Some("Xing");
            if flags & 1 != 0 {
                m.vbr_frames = Some(be(sub(&hs, vo + 8, 4)));
            }
            if flags & 2 != 0 {
                m.vbr_bytes = Some(be(sub(&hs, vo + 12, 4)));
            }
            if let Some(frames) = m.vbr_frames.filter(|f| *f != 0) {
                let used = match m.vbr_bytes.filter(|b| *b != 0) {
                    Some(b) => b,
                    None if info.filesize != 0 => {
                        info.filesize - info.id3v2.as_ref().map(|t| t.headerlength).unwrap_or(0) - if info.id3v1.is_some() { 128 } else { 0 }
                    }
                    None => 0,
                };
                let flf = N::I(used).div(N::I(frames));
                let ch = num(&info.audio, "channels").unwrap_or(N::I(0));
                let sr = N::I(info.mpeg.as_ref().expect("set").sample_rate);
                let br = if layer == 1 {
                    flf.div(N::I(4)).mul(sr).mul(N::I(2).div(ch)).div(N::I(12))
                } else {
                    flf.mul(sr).mul(N::I(2).div(ch)).div(N::I(144))
                };
                info.aset("bitrate", br.to_value());
                info.mpeg.as_mut().expect("set").framelength = Some(flf.f().floor() as i64);
            }
            if sub(&hs, vo + 120, 4) == b"LAME"
                && let Some(e) = parse_lame(&hs, vo, info)
            {
                expected_bytes = e;
            }
        } else {
            let m = info.mpeg.as_mut().expect("set");
            m.bitrate_mode = Some("cbr".into());
            if recursive {
                m.bitrate_mode = Some("vbr".into());
                let (ok, _) = recursive_frame_scanning(src, offset, &mut next, true, info.avdataoffset, info.avdataend);
                if ok {
                    recursive = false;
                    info.mpeg.as_mut().expect("set").bitrate_mode = Some("cbr".into());
                }
            }
        }
    }

    let avlen = info.avdataend - info.avdataoffset;
    if expected_bytes > 0 && expected_bytes != avlen && expected_bytes < avlen && avlen - expected_bytes == 1 {
        info.avdataend -= 1;
    }

    // Free-format streams without a VBR header (FreeFormatFrameLength()) are not ported.

    let m = info.mpeg.as_mut().expect("set");
    if m.vbr_frames.is_some_and(|f| f != 0) && matches!(m.bitrate_mode.as_deref(), Some("vbr" | "abr")) {
        let bytes_per_frame = if m.version == "1" && m.layer == 1 {
            384
        } else if (m.version == "2" || m.version == "2.5") && m.layer == 3 {
            576
        } else {
            1152
        };
        let sr = num(&info.audio, "sample_rate").unwrap_or(N::I(0));
        let m = info.mpeg.as_mut().expect("set");
        let vbr_bitrate = match m.vbr_bytes {
            Some(bytes) => N::I(bytes).div(N::I(m.vbr_frames.unwrap_or(1))).mul(N::I(8)).mul(sr.div(N::I(bytes_per_frame))),
            None => N::I(0),
        };
        m.vbr_bitrate = Some(vbr_bitrate);
        if vbr_bitrate.f() > 0.0 {
            m.bitrate = Some(Br::N(vbr_bitrate));
            info.aset("bitrate", vbr_bitrate.to_value());
        }
    }

    if recursive {
        let (ok, bitrates) = recursive_frame_scanning(src, offset, &mut next, scan_as_cbr, info.avdataoffset, info.avdataend);
        if !ok {
            return false;
        }
        let m = info.mpeg.as_mut().expect("set");
        if !bitrates.is_empty()
            && m.bitrate_mode.as_deref() == Some("vbr")
            && let Some(vbr) = m.vbr_bitrate.filter(|v| v.truthy())
            && bitrates.len() == 1
        {
            let cbr = *bitrates.keys().next().expect("one key") as f64;
            if cbr != 0.0 && ((vbr.f() - cbr).abs() / cbr) < 0.01 {
                m.bitrate_mode = Some("cbr".into());
            }
        }
    }
    true
}

/// The LAME tag part of `decodeMPEGaudioHeader()` → `$ExpectedNumberOfAudioBytes`.
fn parse_lame(hs: &[u8], vo: usize, info: &mut Info) -> Option<i64> {
    let m = info.mpeg.as_mut().expect("set");
    let long = sub(hs, vo + 120, 20).to_vec();
    let mut lame = Lame { short_version: sub(&long, 0, 9).to_vec(), long_version: Some(long.clone()), ..Default::default() };
    let mut numeric = String::new();
    if long.starts_with(b"LAME") {
        let n = long[4..].iter().take_while(|c| c.is_ascii_digit() || **c == b'.' || c.is_ascii_lowercase()).count();
        lame.short_version = long[..4 + n].to_vec();
        numeric = String::from_utf8_lossy(&long[4..4 + n]).into_owned();
    }
    let mut expected = None;
    if !numeric.is_empty() {
        let ints: Vec<i64> = numeric.split('.').map(|p| p.bytes().take_while(u8::is_ascii_digit).fold(0i64, |a, d| a * 10 + (d - b'0') as i64)).collect();
        if ints[0] * 1000 + ints.get(1).copied().unwrap_or(0) >= 3090 {
            lame.long_version = None;
            lame.tagged = true;
            let o = vo as i64 - 0x24;
            let at = |k: i64| (o + k) as usize;
            lame.vbr_quality = byte(hs, at(0x9B));
            lame.short_version = sub(hs, at(0x9C), 9).to_vec();
            let rev = byte(hs, at(0xA5));
            lame.raw_vbr_method = rev & 0x0F;
            lame.vbr_method = lame_vbr_method(lame.raw_vbr_method);
            m.bitrate_mode = Some(lame.vbr_method.chars().take(3).collect());
            lame.lowpass_frequency = byte(hs, at(0xA6)) * 100;
            let flags = byte(hs, at(0xAF));
            lame.nogap_next = flags & 0x40 != 0;
            lame.nogap_prev = flags & 0x80 != 0;
            lame.ath_type = flags & 0x0F;
            lame.raw_abrbitrate_minbitrate = byte(hs, at(0xB0));
            if lame.raw_vbr_method == 2 {
                lame.bitrate_abr = Some(lame.raw_abrbitrate_minbitrate);
            } else if lame.raw_vbr_method != 1 && lame.raw_abrbitrate_minbitrate > 0 {
                lame.bitrate_min = Some(lame.raw_abrbitrate_minbitrate);
            }
            let misc = byte(hs, at(0xB4));
            lame.raw_noise_shaping = misc & 0x03;
            lame.raw_stereo_mode = (misc & 0x1C) >> 2;
            lame.raw_source_sample_freq = (misc & 0xC0) >> 6;
            let preset = be(sub(hs, at(0xB6), 2));
            lame.preset_used_id = preset & 0x07FF;
            lame.preset_used = lame_preset_used(&lame);
            if lame.short_version == b"LAME3.90." && lame.preset_used_id != 0 {
                lame.short_version = b"LAME3.90.3".to_vec();
            }
            let audio_bytes = be(sub(hs, at(0xB8), 4));
            expected = Some(if audio_bytes > 0 { audio_bytes } else { m.vbr_bytes.unwrap_or(0) });
            if lame.raw_vbr_method == 1
                && let Some(Br::N(b)) = m.bitrate
            {
                m.bitrate_mode = Some("cbr".into());
                let c = closest_standard_bitrate(b);
                m.bitrate = Some(Br::N(c));
                m.lame = Some(lame);
                info.aset("bitrate", c.to_value());
                return expected;
            }
        }
    }
    m.lame = Some(lame);
    expected
}

/// `RecursiveFrameScanning( $offset, $nextframetestoffset, $ScanAsCBR )` → (result,
/// `mp3_validity_check_bitrates`).
fn recursive_frame_scanning(src: &Src, offset: i64, next: &mut i64, scan_as_cbr: bool, avdataoffset: i64, avdataend: i64) -> (bool, IndexMap<i64, i64>) {
    let mut first = Info::scratch(avdataoffset, avdataend);
    decode(src, offset, &mut first, false, false, false);
    let first_fl = first.mpeg.as_ref().and_then(|m| m.framelength).unwrap_or(0);
    let first_br = first.mpeg.as_ref().and_then(|m| m.bitrate);
    let mut bitrates: IndexMap<i64, i64> = IndexMap::new();
    for _ in 0..VALID_CHECK_FRAMES {
        if *next + 4 >= avdataend {
            return (true, bitrates);
        }
        let mut t = Info::scratch(avdataoffset, avdataend);
        if decode(src, *next, &mut t, false, false, false) {
            let m = t.mpeg.as_ref().expect("decoded");
            *bitrates.entry(m.bitrate.map(|b| b.n().f() as i64).unwrap_or(0)).or_insert(0) += 1;
            if scan_as_cbr && (m.bitrate.is_none() || first_br.is_none() || m.bitrate.map(|b| b.n().f()) != first_br.map(|b| b.n().f())) {
                return (false, bitrates);
            }
            match m.framelength.filter(|f| *f > 0) {
                Some(fl) => *next += fl,
                None => return (false, bitrates),
            }
        } else if first_fl != 0 && *next + first_fl > avdataend {
            return (true, bitrates);
        } else {
            return (false, bitrates);
        }
    }
    (true, bitrates)
}

/// `getOnlyMPEGaudioInfo( $avdataoffset )`.
pub(crate) fn get_only_mpeg_audio_info(src: &Src, info: &mut Info, avdataoffset: i64) -> bool {
    let size = (128 * 1024).min(info.avdataend - avdataoffset);
    if size <= 0 {
        return false;
    }
    let header = src.read(avdataoffset, size as usize);
    let size = header.len() as i64;
    let mut sso: i64 = 0;
    let mut attempts = 0;
    let mut first: Option<Info> = None;
    let fail = |info: &mut Info| {
        info.audio.shift_remove("bitrate");
        info.mpeg = None;
        false
    };
    while sso < size {
        if sso + 1 >= header.len() as i64 {
            return false;
        }
        let (b0, b1) = (header[sso as usize], header[sso as usize + 1]);
        if b0 == 0xFF && b1 > 0xE0 {
            attempts += 1;
            if attempts >= 1000 {
                return fail(info);
            }
            let mut first_offset: Option<i64> = None;
            if first.is_none() && info.mpeg.is_none() {
                let mut fi = info.clone();
                let off = avdataoffset + sso;
                first_offset = Some(off);
                if decode(src, off, &mut fi, false, false, false) {
                    first = Some(fi);
                }
            }
            let mut dummy = info.clone();
            if decode(src, avdataoffset + sso, &mut dummy, true, false, false) {
                *info = dummy;
                info.avdataoffset = avdataoffset + sso;
                if matches!(info.fileformat.as_str(), "" | "id3" | "ape" | "mp3") {
                    info.fileformat = "mp3".into();
                    info.aset("dataformat", json!("mp3"));
                }
                if let Some(fi) = &first
                    && fi.mpeg.as_ref().and_then(|m| m.bitrate_mode.as_deref()) == Some("vbr")
                {
                    let a = num(&info.audio, "bitrate").unwrap_or(N::I(0)).f();
                    let b = num(&fi.audio, "bitrate").unwrap_or(N::I(0)).f();
                    if (a - b).abs() > 1.0 {
                        let fo = first_offset.unwrap_or(0);
                        *info = fi.clone();
                        info.avdataoffset = fo;
                        info.fileformat = "mp3".into();
                        info.aset("dataformat", json!("mp3"));
                        let mut dummy = info.clone();
                        dummy.mpeg = None;
                        let garbage_end = avdataoffset + sso;
                        if decode(src, garbage_end, &mut dummy, true, true, false) {
                            *info = dummy;
                            info.avdataoffset = garbage_end;
                        }
                    }
                }
                let m = info.mpeg.as_ref().expect("decoded");
                if m.bitrate_mode.as_deref() == Some("vbr") && m.vbr_method.is_none() && !bitrate_histogram(src, info) {
                    return false;
                }
                break;
            }
        }
        sso += 1;
        if avdataoffset + sso >= info.avdataend {
            if info.mpeg.is_none() {
                return fail(info);
            }
            break;
        }
    }
    let Some(m) = info.mpeg.as_ref() else { return false };
    let (ch, mode, sr) = (m.channels, m.channelmode, m.sample_rate);
    info.aset("channels", json!(ch));
    if ch < 1 {
        return false;
    }
    info.aset("channelmode", json!(mode));
    info.aset("sample_rate", json!(sr));
    true
}

/// The `$BitrateHistogram` part of `getOnlyMPEGaudioInfo()` (VBR without a VBR header).
fn bitrate_histogram(src: &Src, info: &mut Info) -> bool {
    let m = info.mpeg.as_ref().expect("decoded");
    let rates: &[i64] = match (m.version, m.layer) {
        ("1", 3) => &[32000, 40000, 48000, 56000, 64000, 80000, 96000, 112000, 128000, 160000, 192000, 224000, 256000, 320000],
        ("1", 2) => &[32000, 48000, 56000, 64000, 80000, 96000, 112000, 128000, 160000, 192000, 224000, 256000, 320000, 384000],
        ("1", 1) => &[32000, 64000, 96000, 128000, 160000, 192000, 224000, 256000, 288000, 320000, 352000, 384000, 416000, 448000],
        (_, 1) => &[32000, 48000, 56000, 64000, 80000, 96000, 112000, 128000, 144000, 160000, 176000, 192000, 224000, 256000],
        _ => &[8000, 16000, 24000, 32000, 40000, 48000, 56000, 64000, 80000, 96000, 112000, 128000, 144000, 160000],
    };
    // Key `None` = 'free'.
    let mut dist: IndexMap<Option<i64>, N> = IndexMap::new();
    dist.insert(None, N::I(0));
    for r in rates {
        dist.insert(Some(*r), N::I(0));
    }

    let (off, end) = (info.avdataoffset, info.avdataend);
    let mut dummy = Info::scratch(off, end);
    let mut pos = off; // ftell()
    let read_pos = |at: i64, n: i64| (at + n).min(src.len).max(at);
    let max_frames_scan = 50000i64;
    let mut max_scan_segments = 10i64;
    let mut fast = false;
    let mut frames_scan_per_segment = (max_frames_scan as f64 / max_scan_segments as f64).ceil() as i64;
    let mut pct_data_scanned = 0.0f64;
    let mut current_segment = 0i64;
    while current_segment < max_scan_segments {
        let mut frames_this_segment = 0i64;
        if pos >= end {
            break;
        }
        let mut scan_start = pos.max(off + ((current_segment as f64) * ((end - off) as f64 / max_scan_segments as f64)).round() as i64);
        if current_segment > 0 {
            let buf = src.read(scan_start, 4096);
            pos = read_pos(scan_start, 4096);
            let mut j = 0usize;
            while (j as i64) < buf.len() as i64 - 4 {
                if buf[j] == 0xFF && buf[j + 1] > 0xE0 {
                    let at = scan_start + j as i64;
                    let ok1 = decode(src, at, &mut dummy, false, false, fast);
                    pos = read_pos(at, 226);
                    if ok1 {
                        let next = at + dummy.mpeg.as_ref().and_then(|m| m.framelength).unwrap_or(0);
                        let ok2 = decode(src, next, &mut dummy, false, false, fast);
                        pos = read_pos(next, 226);
                        if ok2 {
                            scan_start += j as i64;
                            break;
                        }
                    }
                }
                j += 1;
            }
        }
        let mut synch = scan_start;
        while synch < end {
            let ok = decode(src, synch, &mut dummy, false, false, fast);
            pos = read_pos(synch, 226);
            if !ok {
                break;
            }
            fast = true;
            let dm = dummy.mpeg.as_ref().expect("decoded");
            let v = VERSIONS[dm.raw.version as usize].unwrap_or("");
            let l = LAYERS[dm.raw.layer as usize].unwrap_or(0);
            let key = match bitrate_lookup(v, l, dm.raw.bitrate) {
                Some(Br::N(n)) => Some(n.f() as i64),
                _ => None,
            };
            match dm.framelength.filter(|f| *f != 0) {
                None => synch += 1,
                Some(fl) => {
                    let e = dist.entry(key).or_insert(N::I(0));
                    *e = e.add(N::I(1));
                    synch += fl;
                }
            }
            frames_this_segment += 1;
            if frames_scan_per_segment != 0 && frames_this_segment >= frames_scan_per_segment {
                let pct = if end - off != 0 { (pos - scan_start) as f64 / (end - off) as f64 } else { 0.0 };
                if current_segment == 0 && pct * max_scan_segments as f64 >= 1.0 {
                    max_scan_segments = 1;
                    frames_scan_per_segment = max_frames_scan;
                } else {
                    pct_data_scanned += pct;
                    break;
                }
            }
        }
        current_segment += 1;
    }
    if pct_data_scanned > 0.0 {
        for v in dist.values_mut() {
            *v = N::F((v.f() / pct_data_scanned).round());
        }
    }
    let mut bittotal = N::I(0);
    let mut framecounter = N::I(0);
    for (rate, count) in &dist {
        framecounter = framecounter.add(*count);
        if let Some(r) = rate {
            bittotal = bittotal.add(N::I(*r).mul(*count));
        }
    }
    if framecounter.f() == 0.0 {
        return false;
    }
    let distinct = dist.values().filter(|c| c.f() > 0.0).count();
    let bitrate = bittotal.div(framecounter);
    let mode = if distinct > 1 { "vbr" } else { "cbr" };
    let m = info.mpeg.as_mut().expect("decoded");
    m.bitrate = Some(Br::N(bitrate));
    m.bitrate_mode = Some(mode.into());
    info.aset("bitrate", bitrate.to_value());
    info.aset("bitrate_mode", json!(mode));
    true
}

/// `getid3_mp3::Analyze()`.
pub(crate) fn analyze(src: &Src, info: &mut Info) -> bool {
    let initial_offset = info.avdataoffset;
    get_only_mpeg_audio_info(src, info, info.avdataoffset);

    if let Some(mode) = info.mpeg.as_ref().and_then(|m| m.bitrate_mode.clone()) {
        info.aset("bitrate_mode", json!(mode.to_lowercase()));
    }

    let mut current_lame: Option<String> = None;
    let hl = info.id3v2.as_ref().map(|t| t.headerlength);
    let garbage = match hl {
        Some(hl) => info.avdataoffset > hl,
        None => info.avdataoffset > 0 && info.avdataoffset != initial_offset,
    };
    if garbage && info.audio.get("bitrate_mode").and_then(Value::as_str) == Some("cbr") {
        let fl = info.mpeg.as_ref().and_then(|m| m.framelength).unwrap_or(0);
        let lame_bug = match hl.filter(|h| *h != 0) {
            Some(hl) => info.avdataoffset - hl == fl,
            None => info.avdataoffset == fl,
        };
        if lame_bug {
            info.aset("codec", json!("LAME"));
            current_lame = Some("LAME3.".into());
        }
    }

    if let Some(lame) = info.mpeg.as_ref().and_then(|m| m.lame.clone()) {
        info.aset("codec", json!("LAME"));
        let trim0 = |v: &[u8]| String::from_utf8_lossy(v).trim_end_matches('\0').to_string();
        if let Some(l) = lame.long_version.as_ref().filter(|l| !l.is_empty()) {
            info.aset("encoder", json!(trim0(l)));
        } else if !lame.short_version.is_empty() {
            info.aset("encoder", json!(trim0(&lame.short_version)));
        }
    }

    let mut current = current_lame.unwrap_or_else(|| info.audio.get("encoder").and_then(Value::as_str).unwrap_or("").to_string());
    if current.starts_with("LAME3.") {
        // (getID3's "does not end with a digit" check never matches, so this always runs.)
        let start = (info.avdataend - 1441).max(0);
        let data = src.read(start, 1441);
        if current.ends_with('a') || current.ends_with('b') {
            current.pop();
        }
        if let Some(p) = super::strpos(&data, current.as_bytes(), 0) {
            const ALLOWED: &[u8] = b"LAME0123456789., (abcdefghijklmnopqrstuvwxyzJFSOND)";
            let rest = &data[p..];
            let n = rest.iter().take_while(|c| ALLOWED.contains(c)).count();
            let new = String::from_utf8_lossy(&rest[..n]).into_owned();
            let encoder = info.audio.get("encoder").and_then(Value::as_str).unwrap_or("").to_string();
            if encoder.is_empty() || new.len() > encoder.len() {
                info.aset("encoder", json!(new));
            }
        }
    }
    if let Some(enc) = info.audio.get("encoder").and_then(Value::as_str).filter(|e| !e.is_empty() && *e != "0") {
        let trimmed = enc.trim_end_matches(['\0', ' ']).to_string();
        info.aset("encoder", json!(trimmed));
    }

    let layer = info.mpeg.as_ref().map(|m| m.layer);
    if let Some(l @ (1 | 2)) = layer {
        info.aset("dataformat", json!(format!("mp{l}")));
    }
    if info.fileformat == "mp3" {
        let df = info.audio.get("dataformat").and_then(Value::as_str).unwrap_or("").to_string();
        if matches!(df.as_str(), "mp1" | "mp2" | "mp3") {
            info.fileformat = df;
        }
    }
    if info.fileformat.is_empty() {
        info.audio.shift_remove("bitrate_mode");
        return false;
    }
    info.mime_type = Some("audio/mpeg".into());
    info.aset("lossless", json!(false));

    if info.playtime_seconds.is_none()
        && let Some(br) = num(&info.audio, "bitrate").filter(|b| b.f() > 0.0)
    {
        let m = info.mpeg.as_ref().expect("decoded");
        let xing = if m.vbr_frames.is_some() { m.framelength.unwrap_or(0) } else { 0 };
        info.playtime_seconds = Some(N::I(info.avdataend - info.avdataoffset - xing).mul(N::I(8)).div(br));
    }

    let options = guess_encoder_options(info);
    info.aset("encoder_options", json!(options));
    true
}

/// `KnownEncoderValues` of `GuessEncoderOptions()`: (abr/min bitrate or `None` = `'**'`,
/// vbr_quality, vbr_method, noise_shaping, stereo_mode, ath_type, lowpass, preset).
const KNOWN_ENCODER_VALUES: &[(Option<i64>, i64, i64, i64, i64, i64, i64, &str)] = &[
    (Some(0xFF), 58, 1, 1, 3, 2, 20500, "--alt-preset insane"),
    (Some(0xFF), 58, 1, 1, 3, 2, 20600, "--alt-preset insane"),
    (Some(0xFF), 57, 1, 1, 3, 4, 20500, "--alt-preset insane"),
    (None, 78, 3, 2, 3, 2, 19500, "--alt-preset extreme"),
    (None, 78, 3, 2, 3, 2, 19600, "--alt-preset extreme"),
    (None, 78, 3, 1, 3, 2, 19600, "--alt-preset extreme"),
    (None, 78, 4, 2, 3, 2, 19500, "--alt-preset fast extreme"),
    (None, 78, 4, 2, 3, 2, 19600, "--alt-preset fast extreme"),
    (None, 78, 3, 2, 3, 4, 19000, "--alt-preset standard"),
    (None, 78, 3, 1, 3, 4, 19000, "--alt-preset standard"),
    (None, 78, 4, 2, 3, 4, 19000, "--alt-preset fast standard"),
    (None, 78, 4, 1, 3, 4, 19000, "--alt-preset fast standard"),
    (None, 88, 4, 1, 3, 3, 19500, "--r3mix"),
    (None, 88, 4, 1, 3, 3, 19600, "--r3mix"),
    (None, 67, 4, 1, 3, 4, 18000, "--r3mix"),
    (None, 68, 3, 2, 3, 4, 18000, "--alt-preset medium"),
    (None, 68, 4, 2, 3, 4, 18000, "--alt-preset fast medium"),
    (Some(0xFF), 99, 1, 1, 1, 2, 0, "--preset studio"),
    (Some(0xFF), 58, 2, 1, 3, 2, 20600, "--preset studio"),
    (Some(0xFF), 58, 2, 1, 3, 2, 20500, "--preset studio"),
    (Some(0xFF), 57, 2, 1, 3, 4, 20500, "--preset studio"),
    (Some(0xC0), 88, 1, 1, 1, 2, 0, "--preset cd"),
    (Some(0xC0), 58, 2, 2, 3, 2, 19600, "--preset cd"),
    (Some(0xC0), 58, 2, 2, 3, 2, 19500, "--preset cd"),
    (Some(0xC0), 57, 2, 1, 3, 4, 19500, "--preset cd"),
    (Some(0xA0), 78, 1, 1, 3, 2, 18000, "--preset hifi"),
    (Some(0xA0), 58, 2, 2, 3, 2, 18000, "--preset hifi"),
    (Some(0xA0), 57, 2, 1, 3, 4, 18000, "--preset hifi"),
    (Some(0x80), 67, 1, 1, 3, 2, 18000, "--preset tape"),
    (Some(0x80), 67, 1, 1, 3, 2, 15000, "--preset radio"),
    (Some(0x70), 67, 1, 1, 3, 2, 15000, "--preset fm"),
    (Some(0x70), 58, 2, 2, 3, 2, 16000, "--preset tape/radio/fm"),
    (Some(0x70), 57, 2, 1, 3, 4, 16000, "--preset tape/radio/fm"),
    (Some(0x38), 58, 2, 2, 0, 2, 10000, "--preset voice"),
    (Some(0x38), 57, 2, 1, 0, 4, 15000, "--preset voice"),
    (Some(0x38), 57, 2, 1, 0, 4, 16000, "--preset voice"),
    (Some(0x28), 65, 1, 1, 0, 2, 7500, "--preset mw-us"),
    (Some(0x28), 65, 1, 1, 0, 2, 7600, "--preset mw-us"),
    (Some(0x28), 58, 2, 2, 0, 2, 7000, "--preset mw-us"),
    (Some(0x28), 57, 2, 1, 0, 4, 10500, "--preset mw-us"),
    (Some(0x28), 57, 2, 1, 0, 4, 11200, "--preset mw-us"),
    (Some(0x28), 57, 2, 1, 0, 4, 8800, "--preset mw-us"),
    (Some(0x18), 58, 2, 2, 0, 2, 4000, "--preset phon+/lw/mw-eu/sw"),
    (Some(0x18), 58, 2, 2, 0, 2, 3900, "--preset phon+/lw/mw-eu/sw"),
    (Some(0x18), 57, 2, 1, 0, 4, 5900, "--preset phon+/lw/mw-eu/sw"),
    (Some(0x18), 57, 2, 1, 0, 4, 6200, "--preset phon+/lw/mw-eu/sw"),
    (Some(0x18), 57, 2, 1, 0, 4, 3200, "--preset phon+/lw/mw-eu/sw"),
    (Some(0x10), 58, 2, 2, 0, 2, 3800, "--preset phone"),
    (Some(0x10), 58, 2, 2, 0, 2, 3700, "--preset phone"),
    (Some(0x10), 57, 2, 1, 0, 4, 5600, "--preset phone"),
];

/// `getid3_mp3::GuessEncoderOptions()`.
pub(crate) fn guess_encoder_options(info: &Info) -> String {
    let default_m = MpegAudio::default();
    let m = info.mpeg.as_ref().unwrap_or(&default_m);
    let lame = m.lame.as_ref();
    let mode = info.audio.get("bitrate_mode").and_then(Value::as_str).unwrap_or("").to_string();
    let audio_bitrate = num(&info.audio, "bitrate");
    let mut eo = String::new();
    const NAMED_PRESET_BITRATES: [i64; 9] = [16, 24, 40, 56, 112, 128, 160, 192, 256];

    if m.vbr_method == Some("Fraunhofer") && m.vbr_quality.is_some_and(|q| q != 0) {
        eo = format!("VBR q{}", m.vbr_quality.unwrap_or(0));
    } else if let Some(l) = lame.filter(|l| !l.preset_used.is_empty() && l.tagged && !NAMED_PRESET_BITRATES.contains(&l.preset_used_id)) {
        eo = l.preset_used.clone();
    } else if let Some(l) = lame.filter(|l| l.tagged && l.vbr_quality != 0) {
        let key = (l.vbr_quality, l.raw_vbr_method, l.raw_noise_shaping, l.raw_stereo_mode, l.ath_type, l.lowpass_frequency);
        let lookup = |abr: Option<i64>| {
            KNOWN_ENCODER_VALUES.iter().rev().find(|e| e.0 == abr && (e.1, e.2, e.3, e.4, e.5, e.6) == key).map(|e| e.7)
        };
        if let Some(p) = lookup(Some(l.raw_abrbitrate_minbitrate)).or_else(|| lookup(None)) {
            eo = p.to_string();
        } else if mode == "vbr" {
            let v = 10.0 - (l.vbr_quality as f64 / 10.0).ceil();
            let q = 100.0 - l.vbr_quality as f64 - v * 10.0;
            eo = format!("-V{} -q{}", php_num_str(N::F(v)), php_num_str(N::F(q)));
        } else if mode == "cbr" {
            eo = format!("{}{}", mode.to_uppercase(), php_num_str(N::F((audio_bitrate.unwrap_or(N::I(0)).f() / 1000.0).ceil())));
        } else {
            eo = mode.to_uppercase();
        }
    } else if let Some(abr) = lame.and_then(|l| l.bitrate_abr).filter(|a| *a != 0) {
        eo = format!("ABR{abr}");
    } else if let Some(br) = audio_bitrate.filter(|b| b.truthy()) {
        eo = if mode == "cbr" { format!("{}{}", mode.to_uppercase(), php_num_str(N::F((br.f() / 1000.0).round()))) } else { mode.to_uppercase() };
    }

    if let Some(min) = lame.and_then(|l| l.bitrate_min).filter(|b| *b != 0) {
        eo.push_str(&format!(" -b{min}"));
    }
    if m.bitrate == Some(Br::Free) {
        eo.push_str(" --freeformat");
    }
    if lame.is_some_and(|l| l.nogap_prev || l.nogap_next) {
        eo.push_str(" --nogap");
    }
    if let Some(l) = lame.filter(|l| l.lowpass_frequency != 0) {
        let mut parts: Vec<String> = eo.splitn(4, ' ').map(str::to_string).collect();
        if parts[0] == "--r3mix" {
            if parts.len() < 2 {
                parts.push(String::new());
            }
            parts[1] = "r3mix".into();
        }
        if matches!(parts[0].as_str(), "--preset" | "--alt-preset" | "--r3mix") {
            let mut second = parts.get(1).cloned().unwrap_or_default();
            if second == "fast" {
                second = format!("{second} {}", parts.get(2).cloned().unwrap_or_default());
            }
            if matches!(
                second.as_str(),
                "portable" | "medium" | "standard" | "extreme" | "insane" | "fast portable" | "fast medium" | "fast standard" | "fast extreme" | "fast insane" | "r3mix"
            ) {
                let expected = [
                    ("insane", 20500),
                    ("insane", 20600),
                    ("medium", 18000),
                    ("fast medium", 18000),
                    ("extreme", 19500),
                    ("extreme", 19600),
                    ("fast extreme", 19500),
                    ("fast extreme", 19600),
                    ("standard", 19000),
                    ("fast standard", 19000),
                    ("r3mix", 19500),
                    ("r3mix", 19600),
                    ("r3mix", 18000),
                ];
                let lp = l.lowpass_frequency;
                if !expected.contains(&(second.as_str(), lp)) && lp < 22050 && (lp as f64 / 1000.0).round() < (m.sample_rate as f64 / 2000.0).round() {
                    eo.push_str(&format!(" --lowpass {lp}"));
                }
            }
        }
    }
    if let Some(l) = lame.filter(|l| l.tagged) {
        let sr = m.sample_rate;
        let ssf = l.raw_source_sample_freq;
        if sr == 44100 && ssf != 1 {
            eo.push_str(" --resample 44100");
        } else if sr == 48000 && ssf != 2 {
            eo.push_str(" --resample 48000");
        } else if sr < 44100 && matches!(ssf, 1..=3) {
            let parts: Vec<&str> = eo.splitn(4, ' ').collect();
            let second = parts.get(1).copied().unwrap_or("");
            match parts[0] {
                "--preset" | "--alt-preset" => {
                    if matches!(second, "fast" | "portable" | "medium" | "standard" | "extreme" | "insane") {
                        eo.push_str(&format!(" --resample {sr}"));
                    } else {
                        let expected = [
                            ("phon+/lw/mw-eu/sw", 16000),
                            ("mw-us", 24000),
                            ("mw-us", 32000),
                            ("mw-us", 16000),
                            ("phone", 16000),
                            ("phone", 11025),
                            ("radio", 32000),
                            ("fm/radio", 32000),
                            ("fm", 32000),
                            ("voice", 32000),
                        ];
                        if !expected.contains(&(second, sr)) {
                            eo.push_str(&format!(" --resample {sr}"));
                        }
                    }
                }
                _ => eo.push_str(&format!(" --resample {sr}")),
            }
        }
    }
    if eo.is_empty() && audio_bitrate.is_some_and(|b| b.truthy()) && !php_empty(info.audio.get("bitrate_mode")) {
        eo = mode.to_uppercase();
    }
    eo
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_standard_bitrates() {
        assert_eq!(closest_standard_bitrate(N::I(128000)), N::I(128000));
        assert_eq!(closest_standard_bitrate(N::I(129000)), N::I(128000));
        assert_eq!(closest_standard_bitrate(N::I(32000)), N::I(32000));
        assert!(header_bytes_valid(&[0xFF, 0xFB, 0x90, 0x64]));
        assert!(!header_bytes_valid(&[0xFF, 0xFB, 0xF0, 0x64]));
    }
}
