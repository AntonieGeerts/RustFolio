//! `module.audio-video.quicktime.php` (`getid3_quicktime`) — the atoms that feed the values
//! WordPress reads: `ftyp`, `mvhd`, `tkhd`, `mdhd`, `hdlr`, `stbl`/`stsd`/`stts`, `esds`,
//! `mdat` (including MPEG audio stored in it) and iTunes `covr` cover art. Tag atoms
//! (`©nam`, `----`, `keys`/`data` ...) only feed `$info['quicktime']['comments']`, which
//! WordPress does not read, and are skipped. Compressed movie headers (`cmov`/`cmvd`) are
//! reported as not ported.

use super::{Info, N, Picture, Src, be, mp3, php_empty, php_num_str, sub, tail};
use serde_json::{Value, json};

/// `getid3_lib::DateMac2Unix()` offset.
const MAC_EPOCH: i64 = 2082844800;

/// The PHP memory limit assumed for `$info['php_memory_limit']` (WordPress'
/// `WP_MAX_MEMORY_LIMIT` default, 256M): it caps the `stts` entries scanned.
const PHP_MEMORY_LIMIT: i64 = 268_435_456;

/// What a parent atom needs from a parsed child (`$atom_structure`, or `false`).
#[derive(Default)]
struct Atom {
    /// `$atom_structure['creation_time_unix']` (mvhd / tkhd / mdhd).
    creation_time_unix: Option<i64>,
    /// `data_format` of each `$atom_structure['sample_description_table']` entry (stsd).
    sample_formats: Option<Vec<Vec<u8>>>,
    /// `$atom_structure['time_to_sample_table']` as (sample_count, sample_duration) (stts).
    time_to_sample: Option<Vec<(i64, i64)>>,
}

/// The parts of `$info['quicktime']` the analysis reads back.
struct Qt<'a> {
    src: &'a Src,
    /// `$info['quicktime']['time_scale']`.
    time_scale: Option<i64>,
    /// `$info['quicktime']['stts_framecount']`.
    stts_framecount: Vec<i64>,
    /// `isset( $info['quicktime']['video'] )`.
    video: bool,
    /// `isset( $info['quicktime']['audio'] )`.
    audio: bool,
    /// `$info['quicktime']['ftyp']['signature']`.
    ftyp_signature: Option<Vec<u8>>,
    /// `$info['quicktime']['comments']['picture']`.
    pictures: Vec<Picture>,
    /// The file pointer after the current top-level atom was read (`$this->fread( 4 )` in mdat).
    fp_after: i64,
    /// An atom the port does not handle was met.
    unsupported: bool,
}

/// `substr( $s, $start, $len )` with PHP's negative-length semantics.
fn ps(s: &[u8], start: usize, len: i64) -> &[u8] {
    if len >= 0 {
        return sub(s, start, len as usize);
    }
    let end = s.len() as i64 + len;
    if start >= s.len() || end <= start as i64 { &[] } else { &s[start..end as usize] }
}

/// `getid3_lib::FixedPoint16_16()`.
fn fixed16_16(s: &[u8]) -> f64 {
    be(sub(s, 0, 2)) as f64 + be(sub(s, 2, 2)) as f64 / 65536.0
}

/// `quicktime_read_mp4_descr_length( $data, &$offset )`.
fn read_mp4_descr_length(data: &[u8], offset: &mut usize) -> i64 {
    let mut num_bytes = 0;
    let mut length: i64 = 0;
    loop {
        let b = data.get(*offset).copied().unwrap_or(0) as i64;
        *offset += 1;
        length = (length << 7) | (b & 0x7F);
        let more = b & 0x80 != 0 && num_bytes < 4;
        num_bytes += 1;
        if !more {
            break;
        }
    }
    length
}

/// `QuicktimeVideoCodecLookup( $codecid )`.
fn video_codec_lookup(id: &[u8]) -> &'static str {
    match id {
        b".SGI" => "SGI",
        b"3IV1" => "3ivx MPEG-4 v1",
        b"3IV2" => "3ivx MPEG-4 v2",
        b"3IVX" => "3ivx MPEG-4",
        b"8BPS" => "Planar RGB",
        b"avc1" => "H.264/MPEG-4 AVC",
        b"avr " => "AVR-JPEG",
        b"b16g" => "16Gray",
        b"b32a" => "32AlphaGray",
        b"b48r" => "48RGB",
        b"b64a" => "64ARGB",
        b"base" => "Base",
        b"clou" => "Cloud",
        b"cmyk" => "CMYK",
        b"cvid" => "Cinepak",
        b"dmb1" => "OpenDML JPEG",
        b"dvc " => "DVC-NTSC",
        b"dvcp" => "DVC-PAL",
        b"dvpn" => "DVCPro-NTSC",
        b"dvpp" => "DVCPro-PAL",
        b"fire" => "Fire",
        b"flic" => "FLC",
        b"gif " => "GIF",
        b"h261" => "H261",
        b"h263" => "H263",
        b"hvc1" => "H.265/HEVC",
        b"IV41" => "Indeo4",
        b"jpeg" => "JPEG",
        b"kpcd" => "PhotoCD",
        b"mjpa" => "Motion JPEG-A",
        b"mjpb" => "Motion JPEG-B",
        b"msvc" => "Microsoft Video1",
        b"myuv" => "MPEG YUV420",
        b"path" => "Vector",
        b"png " => "PNG",
        b"PNTG" => "MacPaint",
        b"qdgx" => "QuickDrawGX",
        b"qdrw" => "QuickDraw",
        b"raw " => "RAW",
        b"ripl" => "WaterRipple",
        b"rpza" => "Video",
        b"smc " => "Graphics",
        // getID3 assigns 'SVQ1' twice; the second value wins.
        b"SVQ1" => "Sorenson Video 3",
        b"syv9" => "Sorenson YUV9",
        b"tga " => "Targa",
        b"tiff" => "TIFF",
        b"WRAW" => "Windows RAW",
        b"WRLE" => "BMP",
        b"y420" => "YUV420",
        b"yuv2" => "ComponentVideo",
        b"yuvs" => "ComponentVideoUnsigned",
        b"yuvu" => "ComponentVideoSigned",
        _ => "",
    }
}

/// `QuicktimeAudioCodecLookup( $codecid )` — only reached with `'mp4a'` by `stsd`.
fn audio_codec_lookup(id: &[u8]) -> &'static str {
    match id {
        b"mp4a" | b"aac " => "ISO/IEC 14496-3 AAC",
        _ => "",
    }
}

/// `QuicktimeColorNameLookup( $colordepthid ) != 'invalid'`.
fn color_depth_valid(depth: i64) -> bool {
    matches!(depth, 1 | 2 | 4 | 8 | 16 | 24 | 32 | 33 | 34 | 36 | 40)
}

/// A PHP binary string as stored in `$info` (four-character codes are ASCII in practice).
fn bstr(b: &[u8]) -> Value {
    json!(super::latin1(b))
}

/// PHP `max( $a, $b )` (the first argument wins ties).
fn php_max(a: Option<N>, b: N) -> N {
    match a {
        Some(a) if a.f() >= b.f() => a,
        _ => b,
    }
}

impl Qt<'_> {
    /// `QuicktimeParseContainerAtom( $atom_data, ... )` (`None` = `false`).
    fn parse_container(&mut self, info: &mut Info, data: &[u8], parent: &[u8]) -> Option<Vec<Atom>> {
        if data.len() == 4 && be(data) == 0 {
            return None;
        }
        let mut out = Vec::new();
        let mut off = 0usize;
        while off < data.len() {
            let size = be(sub(data, off, 4));
            let name = sub(data, off + 4, 4).to_vec();
            let subdata = ps(data, off + 8, size - 8);
            if size == 0 {
                if data.len() > 12 {
                    off += 4;
                    continue;
                }
                break;
            }
            if (subdata.len() as i64) < size - 8 {
                break;
            }
            let subdata = subdata.to_vec();
            out.push(self.parse_atom(info, &name, &subdata, parent).unwrap_or_default());
            if size < 0 {
                break;
            }
            off += size as usize;
        }
        if out.is_empty() { None } else { Some(out) }
    }

    /// `QuicktimeParseAtom( $atomname, $atomsize, $atom_data, ... )` (`None` = `false`).
    fn parse_atom(&mut self, info: &mut Info, name: &[u8], data: &[u8], parent: &[u8]) -> Option<Atom> {
        let mut atom = Atom::default();
        if name.starts_with(b"\x00\x00\x00") {
            self.parse_container(info, data, name);
            return Some(atom);
        }
        match name {
            b"moov" | b"moof" | b"trak" | b"traf" | b"clip" | b"matt" | b"edts" | b"tref" | b"mdia" | b"minf" | b"dinf" | b"nmhd" | b"udta" | b"rmra" | b"rmda" | b"gmhd" | b"ilst" => {
                let subs = self.parse_container(info, data, name);
                if name == b"moov" {
                    // `$info['quicktime']['moov']['subatoms'][0]['creation_time_unix']`.
                    atom.creation_time_unix = subs.and_then(|s| s.into_iter().next()).and_then(|a| a.creation_time_unix);
                }
            }
            b"cmov" => {
                self.unsupported = true;
            }
            b"meta" => {
                self.parse_container(info, data, name);
            }
            b"stbl" => {
                let subs = self.parse_container(info, data, name).unwrap_or_default();
                let mut is_video = false;
                let mut framerate = N::I(0);
                let mut framecount = 0;
                for sa in &subs {
                    if let Some(formats) = &sa.sample_formats {
                        if formats.iter().any(|f| f == b"avc1" || f == b"mp4v") {
                            is_video = true;
                        }
                    } else if let Some(tts) = &sa.time_to_sample {
                        for &(count, duration) in tts {
                            if duration > 0
                                && let Some(ts) = self.time_scale.filter(|t| *t != 0)
                            {
                                framerate = N::F((ts as f64 / duration as f64 * 1000.0).round() / 1000.0);
                                framecount = count;
                            }
                        }
                    }
                }
                if is_video && framerate.truthy() {
                    self.video = true;
                    info.vset("frame_rate", framerate.to_value());
                }
                if is_video && framecount != 0 {
                    self.video = true;
                }
            }
            b"covr" if parent != b"udta" => self.parse_covr(data),
            b"stsd" => atom.sample_formats = Some(self.parse_stsd(info, data)).filter(|f| !f.is_empty()),
            b"stts" => {
                let entries = be(sub(data, 4, 4));
                let max = (PHP_MEMORY_LIMIT / 10000).min(entries);
                let mut off = 8usize;
                let mut frames_count: i64 = 0;
                let mut table = Vec::new();
                for _ in 0..max.max(0) {
                    let count = be(sub(data, off, 4));
                    let duration = be(sub(data, off + 4, 4));
                    off += 8;
                    frames_count += count;
                    table.push((count, duration));
                }
                self.stts_framecount.push(frames_count);
                atom.time_to_sample = Some(table).filter(|t| !t.is_empty());
            }
            b"hdlr" => {
                if sub(data, 8, 4) == b"STpn" && sub(data, 12, 4) == b"zzzz" {
                    info.vset("dataformat", json!("quicktimevr"));
                }
            }
            b"mdhd" => {
                let creation = be(sub(data, 4, 4));
                let ts = be(sub(data, 12, 4));
                if ts == 0 {
                    return None; // 'Corrupt Quicktime file: mdhd.time_scale == zero'
                }
                self.update_time_scale(ts);
                atom.creation_time_unix = Some(creation - MAC_EPOCH);
            }
            b"mvhd" => {
                let creation = be(sub(data, 4, 4));
                let ts = be(sub(data, 12, 4));
                let duration = be(sub(data, 16, 4));
                if ts == 0 {
                    return None; // 'Corrupt Quicktime file: mvhd.time_scale == zero'
                }
                atom.creation_time_unix = Some(creation - MAC_EPOCH);
                self.update_time_scale(ts);
                info.playtime_seconds = Some(N::I(duration).div(N::I(ts)));
            }
            b"tkhd" => {
                let flags_raw = be(sub(data, 1, 3));
                atom.creation_time_unix = Some(be(sub(data, 4, 4)) - MAC_EPOCH);
                let m = |o: usize| php_num_str(N::F(fixed16_16(sub(data, o, 4))));
                let rotation = match format!("{}:{}:{}:{}", m(40), m(44), m(52), m(56)).as_str() {
                    "0:1:65535:0" => 90,
                    "65535:0:0:65535" => 180,
                    "0:65535:1:0" => 270,
                    _ => 0,
                };
                let current = super::num(&info.video, "rotate");
                if current.is_none() || (current.is_some_and(|r| r.f() == 0.0) && rotation > 0) {
                    self.video = true;
                    info.vset("rotate", json!(rotation));
                }
                if flags_raw & 0x0001 != 0 {
                    let width = N::F(fixed16_16(sub(data, 76, 4)));
                    let height = N::F(fixed16_16(sub(data, 80, 4)));
                    let has = |k: &str| info.video.get(k).is_some_and(|v| !v.is_null());
                    if !has("resolution_x") || !has("resolution_y") {
                        info.vset("resolution_x", width.to_value());
                        info.vset("resolution_y", height.to_value());
                    }
                    let x = php_max(super::num(&info.video, "resolution_x"), width);
                    let y = php_max(super::num(&info.video, "resolution_y"), height);
                    info.vset("resolution_x", x.to_value());
                    info.vset("resolution_y", y.to_value());
                    self.video = true;
                }
            }
            b"ftyp" => self.ftyp_signature = Some(sub(data, 0, 4).to_vec()),
            // A nested mdat (never seen in practice) would need the file pointer of its parent.
            b"mdat" => {}
            b"esds" => self.parse_esds(info, data),
            b"cmvd" => self.unsupported = true,
            _ => {}
        }
        Some(atom)
    }

    /// `$info['quicktime']['time_scale']` update shared by mvhd and mdhd.
    fn update_time_scale(&mut self, ts: i64) {
        self.time_scale = Some(match self.time_scale {
            Some(cur) if cur < 1000 => cur.max(ts),
            _ => ts,
        });
    }

    /// The `stsd` (Sample Table Sample Description) case → the entries' `data_format`.
    fn parse_stsd(&mut self, info: &mut Info, data: &[u8]) -> Vec<Vec<u8>> {
        let mut entries = be(sub(data, 4, 4));
        if entries > 0x00FF_FFFF {
            entries &= 0x00FF_FFFF;
        }
        let mut formats = Vec::new();
        let mut off = 8usize;
        let mut repeating = false;
        for _ in 0..entries.max(0) {
            if repeating {
                break;
            }
            let size = be(sub(data, off, 4));
            let format = sub(data, off + 4, 4).to_vec();
            let d = ps(data, off + 16, size - 16).to_vec();
            let next = off + size as usize;
            // A zero-sized entry leaves the offset unchanged: every further entry is identical
            // (and would change nothing more).
            repeating = next == off;
            off = next;
            formats.push(format.clone());
            if sub(&d, 1, 54) == b"application/octet-stream;type=com.parrot.videometadata" {
                continue;
            }
            match sub(&d, 4, 4) {
                b"\x00\x00\x00\x00" => {
                    let width = be(sub(&d, 16, 2));
                    let height = be(sub(&d, 18, 2));
                    match format.as_slice() {
                        b"2vuY" | b"avc1" | b"cvid" | b"dvc " | b"dvcp" | b"gif " | b"h263" | b"hvc1" | b"jpeg" | b"kpcd" | b"mjpa" | b"mjpb" | b"mp4v" | b"png " | b"raw " | b"rle " | b"rpza" | b"smc " | b"SVQ1" | b"SVQ3" | b"tiff" | b"v210" | b"v216" | b"v308" | b"v408" | b"v410" | b"yuv2" => {
                            info.fileformat = "mp4".into();
                            info.vset("fourcc", bstr(&format));
                            let codec = video_codec_lookup(&format);
                            if !codec.is_empty() {
                                info.vset("codec", json!(codec));
                            }
                            if width != 0 && height != 0 {
                                info.vset("resolution_x", json!(width));
                                info.vset("resolution_y", json!(height));
                                self.video = true;
                            }
                        }
                        b"qtvr" => info.vset("dataformat", json!("quicktimevr")),
                        b"mp4a" => {
                            self.parse_container(info, tail(&d, 20), b"stsd");
                            self.audio = true;
                            info.aset("codec", json!(audio_codec_lookup(&format)));
                            info.aset("sample_rate", N::F(fixed16_16(sub(&d, 16, 4))).to_value());
                            info.aset("channels", json!(be(sub(&d, 8, 2))));
                            info.aset("bits_per_sample", json!(be(sub(&d, 10, 2))));
                            // The lossless formats listed by getID3 can never be 'mp4a'.
                            info.aset("lossless", json!(false));
                        }
                        _ => {}
                    }
                }
                b"keys" => {}
                _ => {
                    if format != b"mp4s" {
                        let name_len = be(sub(&d, 34, 1));
                        let depth = be(sub(&d, 66, 2));
                        if color_depth_valid(depth) {
                            self.video = true;
                            let codec = if name_len > 0 { sub(&d, 35, name_len as usize).to_vec() } else { format.clone() };
                            info.vset("codec", bstr(&codec));
                            info.vset("bits_per_sample", json!(depth));
                        }
                        info.vset("lossless", json!(false));
                        info.vset("pixel_aspect_ratio", json!(1.0));
                    } else {
                        info.fileformat = "mp4".into();
                    }
                }
            }
            match format.to_ascii_lowercase().as_slice() {
                b"mp4a" => {
                    info.aset("dataformat", json!("mp4"));
                    self.audio = true;
                }
                b"3ivx" | b"3iv1" | b"3iv2" => info.vset("dataformat", json!("3ivx")),
                b"xvid" => info.vset("dataformat", json!("xvid")),
                b"mp4v" => info.vset("dataformat", json!("mpeg4")),
                b"divx" | b"div1" | b"div2" | b"div3" | b"div4" | b"div5" | b"div6" => info.vset("dataformat", json!("divx")),
                _ => {}
            }
        }
        formats
    }

    /// The `esds` (Elementary Stream DeScriptor) case, up to `ES_avgBitrate`.
    fn parse_esds(&mut self, info: &mut Info, data: &[u8]) {
        let byte = |o: usize| data.get(o).copied().unwrap_or(0) as i64;
        let mut off = 4usize;
        if byte(off) != 0x03 {
            return;
        }
        off += 1;
        read_mp4_descr_length(data, &mut off);
        off += 2;
        let flags = byte(off);
        off += 1;
        if flags & 0x40 != 0 {
            return;
        }
        if flags & 0x80 != 0 {
            off += 2;
        }
        if flags & 0x20 != 0 {
            off += 2;
        }
        if byte(off) != 0x04 {
            return;
        }
        off += 1;
        read_mp4_descr_length(data, &mut off);
        off += 1 + 1 + 3 + 4;
        let avg = be(sub(data, off, 4));
        if avg != 0 {
            self.audio = true;
            info.aset("bitrate", json!(avg));
        }
    }

    /// The iTunes `covr` item → `$info['quicktime']['comments']['picture'][]`.
    fn parse_covr(&mut self, data: &[u8]) {
        if sub(data, 2, 2) == b"\x10\xB5" {
            return; // iPhone "smallbox" layout: no picture.
        }
        let mut off = 0usize;
        while off < data.len() {
            let boxsize = be(sub(data, off, 4));
            let boxtype = sub(data, off + 4, 4);
            let boxdata = ps(data, off + 8, boxsize - 8);
            if boxsize <= 1 {
                break;
            }
            off += boxsize as usize;
            if boxtype != b"data" {
                continue;
            }
            let flags = be(sub(boxdata, 1, 3));
            let image = tail(boxdata, 8);
            let has_data = !image.is_empty() && image != b"0";
            let mime = match flags {
                0 | 21 => signature_mime(image).map(str::to_string),
                _ => {
                    if !has_data {
                        continue; // 'Unknown empty "covr" image'
                    }
                    let detected = crate::imagesize::getimagesize_bytes(image, None).map(|s| crate::imagesize::image_type_to_mime_type(s.image_type).to_string()).filter(|m| !m.is_empty());
                    Some(detected.or_else(|| signature_mime(image).map(str::to_string)).unwrap_or_else(|| "image/unknown".into()))
                }
            };
            self.pictures.push(Picture { has_data, image_mime: mime, image_width: None, image_height: None });
        }
    }
}

/// The JPEG / PNG / GIF signature check used for cover art.
fn signature_mime(image: &[u8]) -> Option<&'static str> {
    if image.starts_with(b"\xFF\xD8\xFF") {
        Some("image/jpeg")
    } else if image.starts_with(b"\x89PNG\x0D\x0A\x1A\x0A") {
        Some("image/png")
    } else if image.starts_with(b"GIF") {
        Some("image/gif")
    } else {
        None
    }
}

/// `getid3_quicktime::Analyze()`. `Some(false)` = getID3 stopped with an error (the
/// remaining analysis still runs), `None` = something the port does not handle.
pub(crate) fn analyze(src: &Src, info: &mut Info) -> Option<bool> {
    info.fileformat = "quicktime".into();
    let mut qt = Qt { src, time_scale: None, stts_framecount: Vec::new(), video: false, audio: false, ftyp_signature: None, pictures: Vec::new(), fp_after: 0, unsupported: false };
    let read_buffer = PHP_MEMORY_LIMIT / 4;

    // getID3 seeks to avdataoffset but then parses from offset 0.
    let mut offset: i64 = 0;
    while offset < info.avdataend {
        let header = src.read(offset, 8);
        let mut ext = 0i64;
        let mut atomsize = be(sub(&header, 0, 4));
        let name = sub(&header, 4, 4).to_vec();
        if atomsize == 1 {
            ext = 8;
            atomsize = be(&src.read(offset + 8, 8));
        }
        if offset + atomsize > info.avdataend {
            // 'Atom at offset ... claims to go beyond end-of-file'.
            info.comments_picture.extend(qt.pictures);
            return Some(false);
        }
        if atomsize == 0 {
            break;
        }
        let start = offset + 8 + ext;
        let want = (atomsize - ext).min(read_buffer).max(0);
        qt.fp_after = (start + want).min(src.len).max(start.min(src.len));
        // mdat payloads (and padding atoms) are never read back.
        let data = if matches!(name.as_slice(), b"mdat" | b"free" | b"skip" | b"wide") { Vec::new() } else { src.read(start, want as usize) };
        if name == b"mdat" {
            mdat(&mut qt, info, offset, atomsize);
        } else {
            let atom = qt.parse_atom(info, &name, &data, b"");
            if name == b"moov" {
                info.quicktime_creation_time_unix = atom.and_then(|a| a.creation_time_unix);
            }
        }
        if qt.unsupported {
            return None;
        }
        if atomsize < 0 {
            break;
        }
        offset += atomsize;
    }

    if info.bitrate.is_none()
        && let Some(p) = info.playtime_seconds.filter(|p| p.truthy())
    {
        info.bitrate = Some(N::I(info.avdataend - info.avdataoffset).mul(N::I(8)).div(p));
    }
    if let Some(b) = info.bitrate
        && !info.audio.get("bitrate").is_some_and(|v| !v.is_null())
        && !qt.video
    {
        info.aset("bitrate", b.to_value());
    }
    let audio_bitrate = super::num(&info.audio, "bitrate");
    if let (Some(b), Some(ab)) = (info.bitrate.filter(|b| b.truthy()), audio_bitrate.filter(|b| b.truthy()))
        && php_empty(info.video.get("bitrate"))
        && !php_empty(info.video.get("frame_rate"))
        && !php_empty(info.video.get("resolution_x"))
        && b.f() > ab.f()
    {
        info.vset("bitrate", b.sub(ab).to_value());
    }
    if let Some(p) = info.playtime_seconds.filter(|p| p.truthy())
        && !info.video.get("frame_rate").is_some_and(|v| !v.is_null())
    {
        for &count in &qt.stts_framecount {
            let sps = N::I(count).div(p);
            if sps.f() <= 240.0 {
                info.vset("frame_rate", sps.to_value());
                break;
            }
        }
    }
    if info.audio.get("dataformat").and_then(Value::as_str) == Some("mp4") {
        info.fileformat = "mp4".into();
        if php_empty(info.video.get("resolution_x")) {
            info.mime_type = Some("audio/mp4".into());
            info.video.shift_remove("dataformat");
        } else {
            info.mime_type = Some("video/mp4".into());
        }
    }
    if let Some(sig) = &qt.ftyp_signature
        && [&b"heic"[..], b"heix", b"hevc", b"hevx", b"heim", b"heis", b"hevm", b"hevs"].contains(&sig.as_slice())
        && info.mime_type.as_deref() == Some("video/quicktime")
    {
        info.fileformat = "heif".into();
        info.mime_type = Some("image/heif".into());
    }
    if php_empty(info.audio.get("dataformat")) && qt.audio {
        info.aset("dataformat", json!("quicktime"));
    }
    if php_empty(info.video.get("dataformat")) && qt.video {
        info.vset("dataformat", json!("quicktime"));
    }
    if info.mime_type.as_deref() == Some("audio/mp4") && php_empty(info.video.get("resolution_x")) && php_empty(info.video.get("resolution_y")) {
        info.video.clear();
    }
    info.comments_picture.extend(qt.pictures);
    Some(true)
}

/// The top-level `mdat` case (`$atomsize > 8`): the media data range, and MPEG audio
/// stored directly in it (detected, as getID3 does, on the 4 bytes after the atom).
fn mdat(qt: &mut Qt<'_>, info: &mut Info, offset: i64, atomsize: i64) {
    if atomsize <= 8 {
        return;
    }
    info.avdataoffset = offset + 8;
    let end = offset + atomsize;
    let head = qt.src.read(qt.fp_after, 4);
    if !mp3::header_bytes_valid(&head) {
        return;
    }
    let mut temp = Info::open(info.filesize);
    temp.avdataoffset = info.avdataoffset;
    temp.avdataend = end;
    mp3::get_only_mpeg_audio_info(qt.src, &mut temp, info.avdataoffset);
    if let Some(m) = temp.mpeg {
        info.aset("dataformat", json!("mp3"));
        info.aset("codec", json!(if m.lame_short_version().is_some() { "LAME" } else { "mp3" }));
        info.aset("sample_rate", json!(m.sample_rate()));
        info.aset("channels", json!(m.channels()));
        let br = m.bitrate_value();
        info.aset("bitrate", br.clone());
        info.aset("bitrate_mode", json!(m.bitrate_mode_lower()));
        info.bitrate = N::from_value(&br);
        info.mpeg = Some(m);
    }
}
