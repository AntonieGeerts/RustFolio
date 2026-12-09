//! `module.audio-video.riff.php` (`getid3_riff`) — the RIFF/WAVE path, including MPEG audio
//! inside WAVE. AVI, AIFF, CD-DA and WAVE files carrying AC-3 / DTS / WavPack / LiteWave data
//! are reported as not ported.

use super::{Info, N, Src, le, mp3, php_empty, sub, tables, tags};
use regex::bytes::Regex;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

/// A chunk recorded by `ParseRIFF()`.
struct Chunk {
    offset: i64,
    size: i64,
    data: Option<Vec<u8>>,
}

/// `ParseRIFF( $startoffset, $maxoffset )` for the top level of a WAVE file → its chunks
/// (`None` = data the port does not handle).
fn parse_riff(src: &Src, info: &mut Info, start: i64, maxoffset: i64) -> Option<Vec<(String, Chunk)>> {
    static AVI_STREAM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u)^[0-9]{2}(wb|pc|dc|db)$").unwrap());
    static MP3_SYNC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s-u)^\xFF[\xE2-\xE7\xF2-\xF7\xFA-\xFF][\x00-\xEB]").unwrap());
    let mut chunks = Vec::new();
    let maxoffset = maxoffset.min(info.avdataend);
    let mut pos = start;
    while pos < maxoffset {
        let head = src.read(pos, 8);
        pos += head.len() as i64;
        if head.len() < 4 {
            break;
        }
        let name: String = head[..4].iter().map(|&c| if c == 0 { '_' } else { c as char }).collect();
        let mut size = le(sub(&head, 4, 4));
        if size == 0 {
            if name == "data" {
                size = info.avdataend - pos;
            } else if name != "JUNK" {
                break;
            }
        }
        if size % 2 != 0 {
            size += 1;
        }
        if name == "LIST" {
            // Sub-lists (INFO, adtl...) only feed `riff.comments`, which WordPress ignores.
            pos += size;
            continue;
        }
        if AVI_STREAM.is_match(name.as_bytes()) {
            pos += size;
            continue;
        }
        let mut chunk = Chunk { offset: pos - 8, size, data: None };
        match name.as_str() {
            "data" => {
                info.avdataoffset = pos;
                info.avdataend = pos + size;
                let test = src.read(pos, 36);
                if !test.is_empty() {
                    let is_ac3 = sub(&test, 0, 2) == b"\x0B\x77" || sub(&test, 8, 2) == b"\x77\x0B";
                    let is_dts = [&b"\x7F\xFE\x80\x01"[..], b"\xFE\x7F\x01\x80", b"\x1F\xFF\xE8\x00", b"\xFF\x1F\x00\xE8"].iter().any(|s| test.starts_with(s));
                    if MP3_SYNC.is_match(sub(&test, 0, 4)) {
                        // Probably MP3 data: getOnlyMPEGaudioInfo() on a temporary getID3 instance.
                        if mp3::header_bytes_valid(sub(&test, 0, 4)) {
                            let mut temp = Info::open(info.filesize);
                            temp.avdataoffset = info.avdataoffset;
                            temp.avdataend = info.avdataend;
                            let ok = mp3::get_only_mpeg_audio_info(src, &mut temp, info.avdataoffset);
                            // A 'free' bitrate is almost certainly a false-match MP3 sync.
                            let real = temp.mpeg.as_ref().and_then(|m| m.bitrate()).is_some_and(|b| matches!(b, mp3::Br::N(n) if n.truthy()));
                            if ok && real {
                                info.audio = temp.audio;
                                info.mpeg = temp.mpeg;
                            }
                        }
                    } else if is_ac3 || is_dts || test.starts_with(b"wvpk") {
                        return None;
                    }
                }
                pos = info.avdataend;
            }
            "iXML" | "bext" | "cart" | "fmt " | "strh" | "strf" | "indx" | "MEXT" | "DISP" | "wamd" | "guan" | "JUNK" | "scot" => {
                if (size < 1048576 || name == "scot") && size > 0 {
                    chunk.data = Some(src.read(pos, size as usize));
                }
                pos += size;
            }
            _ => {
                if size < 2048 {
                    chunk.data = Some(src.read(pos, size as usize));
                }
                pos += size;
            }
        }
        chunks.push((name, chunk));
    }
    Some(chunks)
}

/// `getid3_riff::Analyze()` for RIFF/WAVE.
pub(crate) fn analyze(src: &Src, info: &mut Info) -> Option<bool> {
    let header = src.read(info.avdataoffset, 12);
    let offset = info.avdataoffset + header.len() as i64;
    let riff_type = sub(&header, 0, 4);
    let riff_size = sub(&header, 4, 4);
    let mut subtype = sub(&header, 8, 4).to_vec();
    let header_size = if riff_size == b"\x00\x00\x00\x00" { info.avdataend - 8 } else { le(riff_size) };
    match riff_type {
        b"RIFF" | b"SDSS" | b"RMP3" => {
            if subtype == b"RMP3" {
                subtype = b"WAVE".to_vec();
            }
            if subtype != b"WAVE" {
                return None;
            }
        }
        b"FORM" => return None,
        _ => return Some(false),
    }
    let chunks = parse_riff(src, info, offset, offset + header_size - 4)?;
    if info.avdataend - info.filesize == 1 {
        info.avdataend = info.filesize;
    }
    let first = |name: &str| chunks.iter().find(|(n, _)| n == name).map(|(_, c)| c);

    // case 'WAVE':
    info.fileformat = "wav".into();
    if php_empty(info.audio.get("bitrate_mode")) {
        info.aset("bitrate_mode", json!("cbr"));
    }
    if php_empty(info.audio.get("dataformat")) {
        info.aset("dataformat", json!("wav"));
    }
    if let Some(d) = first("data") {
        info.avdataoffset = d.offset + 8;
        info.avdataend = info.avdataoffset + d.size;
    }
    let mut bits_per_sample_raw = None;
    if let Some(fmt) = first("fmt ").and_then(|c| c.data.as_ref()) {
        let tag = le(sub(fmt, 0, 2));
        if tag == 0x2000 || tag == 0x08AE {
            return None; // AC-3 / LiteWave
        }
        let channels = le(sub(fmt, 2, 2));
        let sample_rate = le(sub(fmt, 4, 4));
        let avg = le(sub(fmt, 8, 4));
        let bits = le(sub(fmt, 14, 2));
        bits_per_sample_raw = Some(bits);
        info.aset("wformattag", json!(tag));
        let bitrate = avg * 8;
        if bitrate == 0 {
            return Some(false);
        }
        let mut stream = Map::new();
        stream.insert("codec".into(), json!(tables::wformattag_lookup(tag as u32)));
        stream.insert("channels".into(), json!(channels));
        stream.insert("sample_rate".into(), json!(sample_rate));
        stream.insert("bitrate".into(), json!(bitrate));
        stream.insert("bits_per_sample".into(), json!(bits));
        info.aset("streams", json!([Value::Object(stream.clone())]));
        for (k, v) in stream {
            if !info.audio.contains_key(&k) {
                info.audio.insert(k, v);
            }
        }
        info.aset("bitrate", json!(bitrate));
        if !info.playtime_seconds.is_some_and(|p| p.truthy()) {
            info.playtime_seconds = Some(N::F(N::I((info.avdataend - info.avdataoffset) * 8).div(N::I(bitrate)).f()));
        }
        info.aset("lossless", json!(first("data").is_some() && tag == 1));
        if avg != 0 {
            info.aset("bitrate", json!(avg * 8));
        }
    }
    if info.avdataend > info.filesize {
        info.avdataend = info.filesize;
    }

    // 'id3 ' chunks (or the misnamed 'ID3 ' / 'tag ').
    let id3 = first("id3 ").or_else(|| first("ID3 ")).or_else(|| first("tag "));
    if let Some(c) = id3
        && let Some(tag) = tags::id3v2_analyze(src, c.offset + 8)
    {
        info.id3v2 = Some(tag);
    }

    if php_empty(info.audio.get("encoder"))
        && let Some(v) = info.mpeg.as_ref().and_then(|m| m.lame_short_version()).filter(|v| !v.is_empty() && *v != b"0")
    {
        info.aset("encoder", json!(super::latin1(v)));
    }
    if info.playtime_seconds.is_none() {
        info.playtime_seconds = Some(N::I(0));
    }
    let mut dataformat = info.audio.get("dataformat").and_then(Value::as_str).unwrap_or("").to_string();
    if let Some(m) = info.mpeg.clone() {
        dataformat = format!("mp{}", m.layer());
        info.aset("dataformat", json!(dataformat));
        info.aset("sample_rate", json!(m.sample_rate()));
        info.aset("channels", json!(m.channels()));
        info.aset("bitrate", m.bitrate_value());
        info.aset("bitrate_mode", json!(m.bitrate_mode_lower()));
        // (`streams[]` is not updated: WordPress unsets `audio.streams`.)
        let opts = mp3::guess_encoder_options(info);
        info.aset("encoder_options", json!(opts));
    }
    if let Some(bits) = bits_per_sample_raw.filter(|b| *b > 0)
        && dataformat != "ac3"
    {
        info.aset("bits_per_sample", json!(bits));
    }
    Some(true)
}
