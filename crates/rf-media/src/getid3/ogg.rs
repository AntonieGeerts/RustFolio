//! `module.audio.ogg.php` (`getid3_ogg`) — Ogg Vorbis and Ogg Opus. Ogg FLAC, Speex, Theora
//! and Skeleton streams are reported as not ported.

use super::{Info, N, Picture, Src, be, le, php_empty, php_num_str, strpos, sub, tail};
use serde_json::{Value, json};
use std::collections::HashMap;

/// `getID3::fread_buffer_size()`.
const FREAD_BUFFER_SIZE: i64 = 32768;

/// `ParseOggPageHeader()` result.
#[derive(Clone, Debug)]
struct Page {
    page_start_offset: i64,
    pcm_abs_position: N,
    page_seqno: i64,
    page_segments: i64,
    segment_table: Vec<i64>,
    page_length: i64,
}

/// `getid3_lib::LittleEndian2Int()` of up to 8 bytes (values past PHP_INT_MAX become floats).
fn le_n(s: &[u8]) -> N {
    let v = s.iter().rev().fold(0u64, |acc, &b| (acc << 8) | b as u64);
    if v <= i64::MAX as u64 { N::I(v as i64) } else { N::F(v as f64) }
}

/// `OggPageSegmentLength( $OggInfoArray, 1 )`.
fn segment_length(page: Option<&Page>) -> i64 {
    let mut len = 0;
    for &v in page.map(|p| p.segment_table.as_slice()).unwrap_or(&[]) {
        len += v;
        if v < 255 {
            break;
        }
    }
    len
}

/// PHP `base64_decode( $s )` (non-strict: characters outside the alphabet are skipped).
fn base64_decode(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// The Ogg reader state: the file pointer (`ftell()`) and `$info['ogg']['pageheader']`.
struct Ogg<'a> {
    src: &'a Src,
    fp: i64,
    pages: HashMap<i64, Page>,
}

impl Ogg<'_> {
    /// `$this->fread( $n )`.
    fn fread(&mut self, n: i64) -> Vec<u8> {
        let v = self.src.read(self.fp, n.max(0) as usize);
        self.fp += v.len() as i64;
        v
    }

    /// `ParseOggPageHeader()` (`None` = `false`).
    fn parse_page_header(&mut self) -> Option<Page> {
        let start = self.fp;
        let mut buf = self.fread(FREAD_BUFFER_SIZE);
        let mut off = 0usize;
        loop {
            let found = sub(&buf, off, 4) == b"OggS";
            off += 1;
            if found {
                break;
            }
            if self.fp - start >= FREAD_BUFFER_SIZE {
                return None;
            }
            if off + 28 > buf.len() {
                if self.fp >= self.src.len {
                    return None;
                }
                let more = self.fread(FREAD_BUFFER_SIZE);
                if more.is_empty() {
                    return None;
                }
                buf.extend(more);
            }
        }
        off += 3;
        let byte = |o: usize| buf.get(o).copied().unwrap_or(0) as i64;
        off += 2; // stream_structver, flags_raw
        let pcm_abs_position = le_n(sub(&buf, off, 8));
        off += 8 + 4; // + stream_serialno
        let page_seqno = le(sub(&buf, off, 4));
        off += 4 + 4; // + page_checksum
        let page_segments = byte(off);
        off += 1;
        let mut segment_table = Vec::new();
        for _ in 0..page_segments {
            segment_table.push(byte(off));
            off += 1;
        }
        let page_length = segment_table.iter().sum();
        let header_end_offset = start + off as i64;
        self.fp = header_end_offset;
        Some(Page { page_start_offset: start, pcm_abs_position, page_seqno, page_segments, segment_table, page_length })
    }

    /// Records a page in `$info['ogg']['pageheader'][ $page_seqno ]`.
    fn record(&mut self, page: &Page) {
        self.pages.insert(page.page_seqno, page.clone());
    }

    /// `ParseVorbisComments()` for Vorbis / Opus → the vendor string and the pictures.
    fn parse_vorbis_comments(&mut self, info: &mut Info, opus: bool, pictures: &mut Vec<Picture>) -> Option<Vec<u8>> {
        let original_offset = self.fp;
        let mut page_no = 1i64;
        let first = self.pages.get(&1)?.clone();
        let comment_start = first.page_start_offset;
        self.fp = comment_start;
        let mut cdo = (27 + first.page_segments) as usize;
        let mut data = self.fread(segment_length(Some(&first)) + cdo as i64);
        cdo += if opus { 8 } else { 7 };

        let vendor_size = le(sub(&data, cdo, 4)).max(0) as usize;
        cdo += 4;
        let vendor = sub(&data, cdo, vendor_size).to_vec();
        cdo += vendor_size;
        let count = le(sub(&data, cdo, 4));
        cdo += 4;
        info.avdataoffset = comment_start + cdo as i64;

        let mut first_picture: Option<Picture> = None;
        'comments: for i in 0..count.max(0) {
            if i >= 10000 {
                break;
            }
            let dataoffset = comment_start + cdo as i64;
            if self.fp < dataoffset + 4
                && let Some(page) = self.parse_page_header()
            {
                self.record(&page);
                page_no += 1;
                splice(&mut data, &mut cdo, &page);
                let n = segment_length(self.pages.get(&page_no));
                let more = self.fread(n);
                data.extend(more);
            }
            let size = le(sub(&data, cdo, 4));
            info.avdataoffset = dataoffset + size + 4;
            cdo += 4;
            while (data.len() as i64 - cdo as i64) < size {
                if size > info.avdataend || size < 0 {
                    break 'comments;
                }
                page_no += 1;
                let Some(page) = self.parse_page_header() else { break };
                self.record(&page);
                splice(&mut data, &mut cdo, &page);
                let Some(p) = self.pages.get(&page_no) else { break };
                let n = segment_length(Some(p));
                if n <= 0 {
                    break;
                }
                let more = self.fread(n);
                data.extend(more);
            }
            let comment = sub(&data, cdo, size.max(0) as usize).to_vec();
            cdo += size.max(0) as usize;
            if comment.is_empty() || comment == b"0" {
                continue;
            }
            let Some(eq) = comment.iter().position(|&c| c == b'=') else { continue };
            let key = comment[..eq].to_ascii_uppercase();
            let value = &comment[eq + 1..];
            match key.as_slice() {
                b"METADATA_BLOCK_PICTURE" => {
                    // parsePICTURE() runs on the shared getID3 instance, so every entry is a copy
                    // of $info['flac']['PICTURE'][0].
                    let pic = first_picture.get_or_insert_with(|| flac_picture(&base64_decode(value))).clone();
                    pictures.push(pic);
                }
                b"COVERART" => {
                    let bytes = base64_decode(value);
                    if let Some(size) = crate::imagesize::getimagesize_bytes(&bytes, None) {
                        let mime = crate::imagesize::image_type_to_mime_type(size.image_type).to_string();
                        if !mime.is_empty() {
                            pictures.push(Picture { has_data: !bytes.is_empty() && bytes != b"0", image_mime: Some(mime), image_width: None, image_height: None });
                        }
                    }
                }
                _ => {}
            }
        }
        self.fp = original_offset;
        Some(vendor)
    }
}

/// Splices the next page's payload into the comment data, keeping absolute offsets (the page
/// header bytes are replaced by zeros), as ParseVorbisComments() does.
fn splice(data: &mut Vec<u8>, cdo: &mut usize, page: &Page) {
    let rest = tail(data, *cdo).to_vec();
    data.truncate((*cdo).min(data.len()));
    let pad = (27 + page.page_segments) as usize;
    data.resize(data.len() + pad, 0);
    *cdo += pad;
    data.extend(rest);
}

/// `getid3_flac::parsePICTURE()` on a string → the `image_mime` / `data` WordPress reads.
fn flac_picture(d: &[u8]) -> Picture {
    let mut p = 4usize;
    let mime_len = be(sub(d, p, 4)).max(0) as usize;
    p += 4;
    let mime = sub(d, p, mime_len).to_vec();
    p += mime_len;
    let descr_len = be(sub(d, p, 4)).max(0) as usize;
    p += 4 + descr_len + 16;
    let datalength = be(sub(d, p, 4)).max(0) as usize;
    p += 4;
    let data = sub(d, p, datalength);
    Picture { has_data: !data.is_empty() && data != b"0", image_mime: Some(super::latin1(&mime)), image_width: None, image_height: None }
}

/// `get_quality_from_nominal_bitrate( $nominal_bitrate )`.
fn quality_from_nominal_bitrate(nominal: i64) -> f64 {
    let b = nominal as f64 / 1000.0;
    let q = if b < 128.0 {
        (b - 64.0) / 16.0
    } else if b < 256.0 {
        b / 32.0
    } else if b < 320.0 {
        (b + 256.0) / 64.0
    } else {
        (b + 1300.0) / 180.0
    };
    (q * 10.0).round() / 10.0
}

/// `getid3_ogg::Analyze()`. `Some(false)` = getID3 stopped with an error (the remaining
/// analysis still runs), `None` = a stream type the port does not handle.
pub(crate) fn analyze(src: &Src, info: &mut Info) -> Option<bool> {
    info.fileformat = "ogg".into();
    let mut ogg = Ogg { src, fp: info.avdataoffset, pages: HashMap::new() };

    // Page 1 - Stream Header
    let page = ogg.parse_page_header()?;
    ogg.record(&page);
    if ogg.fp >= FREAD_BUFFER_SIZE {
        info.fileformat = String::new();
        return Some(false);
    }
    let filedata = ogg.fread(page.page_length);
    // $info['ogg']['bitrate_max'], ['bitrate_nominal'], ['bitrate_min'] (unset when 0xFFFFFFFF).
    let (mut bitrate_max, mut bitrate_nominal, mut bitrate_min) = (None, None, None);
    let opus = if sub(&filedata, 0, 4) == b"fLaC" {
        return None;
    } else if sub(&filedata, 1, 6) == b"vorbis" {
        // ParseVorbisPageHeader() (its return value is ignored).
        info.aset("dataformat", json!("vorbis"));
        info.aset("lossless", json!(false));
        info.aset("channels", json!(le(sub(&filedata, 11, 1))));
        let samplerate = le(sub(&filedata, 12, 4));
        if samplerate != 0 {
            info.aset("sample_rate", json!(samplerate));
            let keep = |v: i64| (v != 0xFFFF_FFFF).then_some(v);
            let (max, nominal, min) = (le(sub(&filedata, 16, 4)), le(sub(&filedata, 20, 4)), le(sub(&filedata, 24, 4)));
            let abr = max == 0xFFFF_FFFF || min == 0xFFFF_FFFF;
            info.aset("bitrate_mode", json!(if abr { "abr" } else { "vbr" }));
            (bitrate_max, bitrate_nominal, bitrate_min) = (keep(max), keep(nominal), keep(min));
        }
        false
    } else if sub(&filedata, 0, 8) == b"OpusHead" {
        // ParseOpusPageHeader()
        info.aset("dataformat", json!("opus"));
        info.mime_type = Some("audio/ogg; codecs=opus".into());
        info.aset("bitrate_mode", json!("vbr"));
        info.aset("lossless", json!(false));
        let version = le(sub(&filedata, 8, 1));
        if !(1..=15).contains(&version) {
            return Some(false);
        }
        let channels = le(sub(&filedata, 9, 1));
        if channels == 0 {
            return Some(false);
        }
        info.aset("channels", json!(channels));
        info.aset("sample_rate_input", json!(le(sub(&filedata, 12, 4))));
        info.aset("sample_rate", json!(48000));
        true
    } else if sub(&filedata, 0, 8) == b"Speex   " || sub(&filedata, 0, 7) == b"\x80theora" || sub(&filedata, 0, 8) == b"fishead\x00" || sub(&filedata, 0, 5) == b"\x7FFLAC" {
        return None;
    } else {
        info.mime_type = None;
        return Some(false);
    };

    // Page 2 - Comment Header
    let page2 = ogg.parse_page_header();
    if let Some(p) = &page2 {
        ogg.record(p);
    }
    let len2 = page2.as_ref().map_or(0, |p| p.page_length);
    let filedata = ogg.fread(len2);
    if opus && sub(&filedata, 0, 8) != b"OpusTags" {
        return Some(false);
    }
    let mut pictures = Vec::new();
    let vendor = ogg.parse_vorbis_comments(info, opus, &mut pictures);
    info.comments_picture.extend(pictures);

    // Last Page - Number of Samples
    let mut bitrate_average: Option<N> = None;
    let chunk_start = (info.avdataend - FREAD_BUFFER_SIZE).max(0);
    let mut last: Vec<u8> = src.read(chunk_start, FREAD_BUFFER_SIZE as usize);
    last.reverse();
    if let Some(mut pos) = strpos(&last, b"SggO", 0).filter(|p| *p != 0) {
        if sub(&last, 13, 8) == b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF" {
            pos = strpos(&last, b"SggO", pos + 1).unwrap_or(0);
        }
        let at = (info.avdataend - (pos as i64 + 4)).max(0);
        ogg.fp = at;
        info.avdataend = at;
        let samples = ogg.parse_page_header().map(|p| p.pcm_abs_position);
        let Some(samples) = samples.filter(|s| s.f() != 0.0) else {
            return Some(false); // 'Corrupt Ogg file: eos.number of samples == zero'
        };
        if let Some(sr) = super::num(&info.audio, "sample_rate").filter(|s| s.truthy()) {
            bitrate_average = Some(N::I(info.avdataend - info.avdataoffset).mul(N::I(8)).mul(sr).div(samples));
        }
    }

    if let Some(b) = bitrate_average.filter(|b| b.truthy()) {
        info.aset("bitrate", b.to_value());
    } else if let Some(b) = bitrate_nominal.filter(|b| *b != 0) {
        info.aset("bitrate", json!(b));
    } else if let (Some(lo), Some(hi)) = (bitrate_min.filter(|b| *b != 0), bitrate_max.filter(|b| *b != 0)) {
        info.aset("bitrate", N::I(lo + hi).div(N::I(2)).to_value());
    }
    if info.audio.get("bitrate").is_some_and(|v| !v.is_null()) && info.playtime_seconds.is_none() {
        let b = super::num(&info.audio, "bitrate").unwrap_or(N::I(0));
        if b.f() == 0.0 {
            return Some(false); // 'Corrupt Ogg file: bitrate_audio == zero'
        }
        info.playtime_seconds = Some(N::F(N::I(info.avdataend - info.avdataoffset).mul(N::I(8)).div(b).f()));
    }

    if let Some(vendor) = vendor {
        let encoder = vendor.strip_prefix(b"Encoded with ").unwrap_or(&vendor);
        let encoder = String::from_utf8_lossy(encoder).into_owned();
        info.aset("encoder", json!(encoder));
        if info.audio.get("dataformat").and_then(Value::as_str) == Some("vorbis") {
            let nominal = bitrate_nominal.unwrap_or(0);
            if encoder.starts_with("Xiph") && encoder.len() >= 8 && &encoder.as_bytes()[5..8] == b"Org" {
                let mode = info.audio.get("bitrate_mode").and_then(Value::as_str).unwrap_or("");
                let channels = super::num(&info.audio, "channels").map_or(0.0, N::f);
                let sr = super::num(&info.audio, "sample_rate").map_or(0.0, N::f);
                if mode == "abr" {
                    info.aset("encoder_options", json!(format!("-b {}", php_num_str(N::F((nominal as f64 / 1000.0).round())))));
                } else if mode == "vbr" && channels == 2.0 && (44100.0..=48000.0).contains(&sr) {
                    info.aset("encoder_options", json!(format!("-q {}", php_num_str(N::F(quality_from_nominal_bitrate(nominal))))));
                }
            }
            if php_empty(info.audio.get("encoder_options")) && nominal != 0 {
                info.aset("encoder_options", json!(format!("Nominal bitrate: {}kbps", (nominal as f64 / 1000.0).round() as i64)));
            }
        }
    }
    Some(true)
}
