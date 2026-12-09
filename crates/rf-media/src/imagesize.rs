//! Image type detection and dimensions — ports of PHP's `getimagesize()` /
//! `exif_imagetype()` / `image_type_to_mime_type()` (ext/standard/image.c) and of
//! WordPress' `wp_get_image_mime()`, `wp_getimagesize()`, `wp_get_webp_info()`,
//! `wp_get_avif_info()` and `wp_is_heic_image_mime_type()`.

use indexmap::IndexMap;
use rf_core::Ctx;

/// `IMAGETYPE_*` constants.
pub mod imagetype {
    pub const UNKNOWN: i64 = 0;
    pub const GIF: i64 = 1;
    pub const JPEG: i64 = 2;
    pub const PNG: i64 = 3;
    pub const SWF: i64 = 4;
    pub const PSD: i64 = 5;
    pub const BMP: i64 = 6;
    pub const TIFF_II: i64 = 7;
    pub const TIFF_MM: i64 = 8;
    pub const JPC: i64 = 9;
    pub const JP2: i64 = 10;
    pub const JPX: i64 = 11;
    pub const JB2: i64 = 12;
    pub const SWC: i64 = 13;
    pub const IFF: i64 = 14;
    pub const WBMP: i64 = 15;
    pub const XBM: i64 = 16;
    pub const ICO: i64 = 17;
    pub const WEBP: i64 = 18;
    pub const AVIF: i64 = 19;
    pub const HEIF: i64 = 20;
}

/// The array returned by `getimagesize()`: `[0]` width, `[1]` height, `[2]` type,
/// `[3]` the `width="" height=""` string, `bits`, `channels`, `mime`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImageSizeInfo {
    pub width: i64,
    pub height: i64,
    pub image_type: i64,
    pub bits: Option<i64>,
    pub channels: Option<i64>,
    pub mime: String,
}

impl ImageSizeInfo {
    /// `$info[3]`.
    pub fn hw_string(&self) -> String {
        format!("width=\"{}\" height=\"{}\"", self.width, self.height)
    }
    /// The PHP array as a value.
    pub fn to_value(&self) -> rf_core::Value {
        let mut m = rf_core::Map::new();
        m.insert("0".into(), self.width.into());
        m.insert("1".into(), self.height.into());
        m.insert("2".into(), self.image_type.into());
        m.insert("3".into(), self.hw_string().into());
        if let Some(b) = self.bits {
            m.insert("bits".into(), b.into());
        }
        if let Some(c) = self.channels {
            m.insert("channels".into(), c.into());
        }
        m.insert("mime".into(), self.mime.clone().into());
        rf_core::Value::Object(m)
    }
}

/// APPn segments collected by `getimagesize( $file, $image_info )` (`APP0` ... `APP15`,
/// first occurrence of each, raw payload).
pub type ImageInfoApps = IndexMap<String, Vec<u8>>;

const SIG_GIF: &[u8] = b"GIF";
const SIG_PSD: &[u8] = b"8BPS";
const SIG_BMP: &[u8] = b"BM";
const SIG_SWF: &[u8] = b"FWS";
const SIG_SWC: &[u8] = b"CWS";
const SIG_JPG: &[u8] = b"\xff\xd8\xff";
const SIG_PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const SIG_TIF_II: &[u8] = b"II\x2a\x00";
const SIG_TIF_MM: &[u8] = b"MM\x00\x2a";
const SIG_JPC: &[u8] = b"\xff\x4f\xff";
const SIG_JP2: &[u8] = b"\x00\x00\x00\x0cjP  \x0d\x0a\x87\x0a";
const SIG_IFF: &[u8] = b"FORM";
const SIG_ICO: &[u8] = b"\x00\x00\x01\x00";
const SIG_RIFF: &[u8] = b"RIFF";
const SIG_WEBP: &[u8] = b"WEBP";

/// `php_getimagetype()`: the `IMAGETYPE_*` of a byte buffer.
pub fn php_getimagetype(data: &[u8]) -> i64 {
    use imagetype::*;
    if data.len() < 3 {
        return UNKNOWN;
    }
    let ft = &data[..3];
    if ft == SIG_GIF {
        return GIF;
    } else if ft == SIG_JPG {
        return JPEG;
    } else if ft == &SIG_PNG[..3] {
        if data.len() < 8 {
            return UNKNOWN;
        }
        return if &data[..8] == SIG_PNG { PNG } else { UNKNOWN };
    } else if ft == SIG_SWF {
        return SWF;
    } else if ft == SIG_SWC {
        return SWC;
    } else if ft == &SIG_PSD[..3] {
        return PSD;
    } else if &ft[..2] == SIG_BMP {
        return BMP;
    } else if ft == SIG_JPC {
        return JPC;
    } else if ft == &SIG_RIFF[..3] {
        if data.len() < 12 {
            return UNKNOWN;
        }
        return if &data[8..12] == SIG_WEBP { WEBP } else { UNKNOWN };
    }
    if data.len() < 4 {
        return UNKNOWN;
    }
    let ft4 = &data[..4];
    if ft4 == SIG_TIF_II {
        return TIFF_II;
    } else if ft4 == SIG_TIF_MM {
        return TIFF_MM;
    } else if ft4 == SIG_IFF {
        return IFF;
    } else if ft4 == SIG_ICO {
        return ICO;
    }
    let twelve = data.len() >= 12;
    if twelve && &data[..12] == SIG_JP2 {
        return JP2;
    }
    if avif::is_avif(data) {
        return AVIF;
    }
    if php_get_wbmp(data).is_some() {
        return WBMP;
    }
    if !twelve {
        return UNKNOWN;
    }
    if php_get_xbm(data).is_some() {
        return XBM;
    }
    UNKNOWN
}

/// `image_type_to_mime_type( $type )`.
pub fn image_type_to_mime_type(t: i64) -> &'static str {
    use imagetype::*;
    match t {
        GIF => "image/gif",
        JPEG => "image/jpeg",
        PNG => "image/png",
        SWF | SWC => "application/x-shockwave-flash",
        PSD => "image/psd",
        BMP => "image/bmp",
        TIFF_II | TIFF_MM => "image/tiff",
        IFF => "image/iff",
        WBMP => "image/vnd.wap.wbmp",
        JPC => "application/octet-stream",
        JP2 => "image/jp2",
        JPX => "image/jpx",
        JB2 => "application/octet-stream",
        XBM => "image/xbm",
        ICO => "image/vnd.microsoft.icon",
        WEBP => "image/webp",
        AVIF => "image/avif",
        HEIF => "image/heif",
        _ => "application/octet-stream",
    }
}

/// `exif_imagetype( $file )` — `None` for `false`.
pub fn exif_imagetype(path: &str) -> Option<i64> {
    let data = read_head(path, 8192)?;
    let t = php_getimagetype(&data);
    (t != imagetype::UNKNOWN).then_some(t)
}

fn read_head(path: &str, n: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(path).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::with_capacity(n.min(65536));
    f.take(n as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn be16(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from(*b.get(o)?) << 8 | u32::from(*b.get(o + 1)?))
}
fn le16(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from(*b.get(o)?) | u32::from(*b.get(o + 1)?) << 8)
}
fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn le32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

/// `getimagesize( $file )` on a byte buffer. `apps` receives the JPEG APPn segments
/// when given (the `$image_info` by-reference argument).
pub fn getimagesize_bytes(data: &[u8], apps: Option<&mut ImageInfoApps>) -> Option<ImageSizeInfo> {
    use imagetype::*;
    let t = php_getimagetype(data);
    let mut r = match t {
        GIF => {
            let w = le16(data, 6)?;
            let h = le16(data, 8)?;
            let flags = *data.get(10)?;
            ImageSizeInfo {
                width: w as i64,
                height: h as i64,
                bits: Some(if flags & 0x80 != 0 { i64::from(flags & 7) + 1 } else { 0 }),
                channels: Some(3),
                ..Default::default()
            }
        }
        JPEG => handle_jpeg(data, apps)?,
        PNG => ImageSizeInfo {
            width: be32(data, 16)? as i64,
            height: be32(data, 20)? as i64,
            bits: Some(i64::from(*data.get(24)?)),
            ..Default::default()
        },
        PSD => ImageSizeInfo { width: be32(data, 18)? as i64, height: be32(data, 14)? as i64, ..Default::default() },
        BMP => handle_bmp(data)?,
        TIFF_II | TIFF_MM => handle_tiff(data, t == TIFF_MM)?,
        ICO => handle_ico(data)?,
        WEBP => handle_webp(data)?,
        AVIF => {
            let f = avif::features(data)?;
            ImageSizeInfo {
                width: f.width as i64,
                height: f.height as i64,
                bits: Some(f.bit_depth as i64),
                channels: Some(f.num_channels as i64),
                ..Default::default()
            }
        }
        WBMP => {
            let (w, h) = php_get_wbmp(data)?;
            ImageSizeInfo { width: w, height: h, ..Default::default() }
        }
        XBM => {
            let (w, h) = php_get_xbm(data)?;
            ImageSizeInfo { width: w, height: h, ..Default::default() }
        }
        IFF => handle_iff(data)?,
        JP2 | JPC | SWF | SWC => return None,
        _ => return None,
    };
    r.image_type = t;
    r.mime = image_type_to_mime_type(t).to_string();
    Some(r)
}

/// PHP `getimagesize( $file [, &$image_info ] )` — `None` for `false`.
pub fn getimagesize(path: &str, apps: Option<&mut ImageInfoApps>) -> Option<ImageSizeInfo> {
    let data = std::fs::read(path).ok()?;
    getimagesize_bytes(&data, apps)
}

fn next_marker(data: &[u8], pos: &mut usize, ff_read: bool) -> u8 {
    const M_EOI: u8 = 0xD9;
    if !ff_read {
        loop {
            let Some(&b) = data.get(*pos) else { return M_EOI };
            *pos += 1;
            if b == 0xff {
                break;
            }
        }
    }
    let mut a = 1;
    let marker;
    loop {
        let Some(&b) = data.get(*pos) else { return M_EOI };
        *pos += 1;
        a += 1;
        if b != 0xff {
            marker = b;
            break;
        }
    }
    if a < 2 {
        return M_EOI;
    }
    marker
}

fn handle_jpeg(data: &[u8], mut apps: Option<&mut ImageInfoApps>) -> Option<ImageSizeInfo> {
    // The stream is positioned after the 3 signature bytes (FF D8 FF).
    let mut pos = 3usize;
    let mut ff_read = true;
    let mut result: Option<ImageSizeInfo> = None;
    loop {
        let marker = next_marker(data, &mut pos, ff_read);
        ff_read = false;
        match marker {
            0xC0..=0xCF if marker != 0xC4 && marker != 0xC8 && marker != 0xCC => {
                if result.is_none() {
                    let length = be16(data, pos);
                    let bits = data.get(pos + 2).copied();
                    let height = be16(data, pos + 3);
                    let width = be16(data, pos + 5);
                    let channels = data.get(pos + 7).copied();
                    let r = ImageSizeInfo {
                        width: width.unwrap_or(0) as i64,
                        height: height.unwrap_or(0) as i64,
                        bits: Some(bits.map(i64::from).unwrap_or(-1)),
                        channels: Some(channels.map(i64::from).unwrap_or(-1)),
                        ..Default::default()
                    };
                    let length = length.unwrap_or(0) as usize;
                    if apps.is_none() || length < 8 {
                        return Some(r);
                    }
                    result = Some(r);
                    pos += length;
                    if pos > data.len() {
                        return result;
                    }
                } else if !skip_variable(data, &mut pos) {
                    return result;
                }
            }
            0xE0..=0xEF => {
                if let Some(apps) = apps.as_deref_mut() {
                    let Some(len) = be16(data, pos) else { return result };
                    if len < 2 {
                        return result;
                    }
                    let len = len as usize - 2;
                    let start = pos + 2;
                    let Some(buf) = data.get(start..start + len) else { return result };
                    let key = format!("APP{}", marker - 0xE0);
                    apps.entry(key).or_insert_with(|| buf.to_vec());
                    pos = start + len;
                } else if !skip_variable(data, &mut pos) {
                    return result;
                }
            }
            0xDA | 0xD9 => return result,
            _ => {
                if !skip_variable(data, &mut pos) {
                    return result;
                }
            }
        }
    }
}

fn skip_variable(data: &[u8], pos: &mut usize) -> bool {
    let Some(len) = be16(data, *pos) else { return false };
    if len < 2 {
        return false;
    }
    *pos += len as usize;
    *pos <= data.len()
}

fn handle_bmp(data: &[u8]) -> Option<ImageSizeInfo> {
    let size = le32(data, 14)?;
    if size == 12 {
        Some(ImageSizeInfo {
            width: le16(data, 18)? as i64,
            height: le16(data, 20)? as i64,
            bits: Some(le16(data, 24)? as i64),
            ..Default::default()
        })
    } else if size > 12 && (size <= 64 || size == 108 || size == 124) {
        let h = le32(data, 22)? as i32;
        Some(ImageSizeInfo {
            width: le32(data, 18)? as i32 as i64,
            height: (h as i64).abs(),
            bits: Some(le16(data, 28)? as i64),
            ..Default::default()
        })
    } else {
        None
    }
}

fn handle_tiff(data: &[u8], motorola: bool) -> Option<ImageSizeInfo> {
    let r16 = |o: usize| if motorola { be16(data, o) } else { le16(data, o) };
    let r32 = |o: usize| if motorola { be32(data, o) } else { le32(data, o) };
    let ifd = r32(4)? as usize;
    let num = r16(ifd)? as usize;
    let (mut w, mut h, mut bits) = (0i64, 0i64, 0i64);
    for i in 0..num {
        let e = ifd + 2 + i * 12;
        let tag = r16(e)?;
        let ty = r16(e + 2)?;
        let val = match ty {
            3 | 8 => r16(e + 8)? as i64,
            4 | 9 => r32(e + 8)? as i64,
            _ => continue,
        };
        match tag {
            0x100 => w = val,
            0x101 => h = val,
            0x102 => bits = val,
            _ => {}
        }
    }
    if w == 0 || h == 0 {
        return None;
    }
    Some(ImageSizeInfo { width: w, height: h, bits: Some(bits), ..Default::default() })
}

fn handle_ico(data: &[u8]) -> Option<ImageSizeInfo> {
    let mut num = le16(data, 4)? as usize;
    let (mut w, mut h, mut bits) = (0i64, 0i64, 0i64);
    let mut o = 6;
    while num > 0 {
        let Some(d) = data.get(o..o + 16) else { break };
        let b = (u32::from(d[7]) << 8) + u32::from(d[6]);
        if i64::from(b) >= bits {
            w = i64::from(d[0]);
            h = i64::from(d[1]);
            bits = i64::from(b);
        }
        o += 16;
        num -= 1;
    }
    if w == 0 {
        w = 256;
    }
    if h == 0 {
        h = 256;
    }
    Some(ImageSizeInfo { width: w, height: h, bits: Some(bits), ..Default::default() })
}

fn handle_webp(data: &[u8]) -> Option<ImageSizeInfo> {
    let buf = data.get(12..30)?;
    if &buf[..3] != b"VP8" {
        return None;
    }
    let (w, h) = match buf[3] {
        b' ' => (u32::from(buf[14]) + ((u32::from(buf[15]) & 0x3F) << 8), u32::from(buf[16]) + ((u32::from(buf[17]) & 0x3F) << 8)),
        b'L' => (
            u32::from(buf[9]) + ((u32::from(buf[10]) & 0x3F) << 8) + 1,
            (u32::from(buf[10]) >> 6) + (u32::from(buf[11]) << 2) + ((u32::from(buf[12]) & 0xF) << 10) + 1,
        ),
        b'X' => (
            u32::from(buf[12]) + (u32::from(buf[13]) << 8) + (u32::from(buf[14]) << 16) + 1,
            u32::from(buf[15]) + (u32::from(buf[16]) << 8) + (u32::from(buf[17]) << 16) + 1,
        ),
        _ => return None,
    };
    Some(ImageSizeInfo { width: w as i64, height: h as i64, bits: Some(8), ..Default::default() })
}

fn handle_iff(data: &[u8]) -> Option<ImageSizeInfo> {
    // "FORM" size "ILBM"/"PBM " then chunks; BMHD holds width/height.
    let kind = data.get(8..12)?;
    if kind != b"ILBM" && kind != b"PBM " {
        return None;
    }
    let mut o = 12;
    while o + 8 <= data.len() {
        let id = &data[o..o + 4];
        let size = be32(data, o + 4)? as usize;
        if id == b"BMHD" {
            let w = be16(data, o + 8)? as i64;
            let h = be16(data, o + 10)? as i64;
            let bits = i64::from(*data.get(o + 16)?);
            if w > 0 && h > 0 && bits > 0 && bits <= 32 {
                return Some(ImageSizeInfo { width: w, height: h, bits: Some(bits), ..Default::default() });
            }
            return None;
        }
        o += 8 + size + (size & 1);
    }
    None
}

/// `php_get_wbmp()`: `(width, height)` when the buffer is a WBMP.
fn php_get_wbmp(data: &[u8]) -> Option<(i64, i64)> {
    let mut it = data.iter().copied();
    if it.next()? != 0 {
        return None;
    }
    loop {
        let i = it.next()?;
        if i & 0x80 == 0 {
            break;
        }
    }
    let mut width: i64 = 0;
    loop {
        let i = it.next()?;
        width = (width << 7) | i64::from(i & 0x7f);
        if width > 2048 {
            return None;
        }
        if i & 0x80 == 0 {
            break;
        }
    }
    let mut height: i64 = 0;
    loop {
        let i = it.next()?;
        height = (height << 7) | i64::from(i & 0x7f);
        if height > 2048 {
            return None;
        }
        if i & 0x80 == 0 {
            break;
        }
    }
    if height == 0 || width == 0 {
        return None;
    }
    Some((width, height))
}

/// `php_get_xbm()`: `#define <name>_width N` / `_height N` lines.
fn php_get_xbm(data: &[u8]) -> Option<(i64, i64)> {
    let text = String::from_utf8_lossy(data);
    let (mut w, mut h) = (0i64, 0i64);
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("#define") {
            continue;
        }
        let (Some(name), Some(val)) = (parts.next(), parts.next()) else { continue };
        let Ok(v) = val.parse::<i64>() else { continue };
        let suffix = name.rsplit('_').next().unwrap_or(name);
        if suffix == "width" {
            w = v;
        } else if suffix == "height" {
            h = v;
        }
        if w != 0 && h != 0 {
            return Some((w, h));
        }
    }
    None
}

/// `wp_is_heic_image_mime_type( $mime_type )`.
pub fn wp_is_heic_image_mime_type(mime: &str) -> bool {
    matches!(mime, "image/heic" | "image/heif" | "image/heic-sequence" | "image/heif-sequence")
}

/// `wp_get_image_mime( $file )` — `None` for `false`.
pub fn wp_get_image_mime(file: &str) -> Option<String> {
    if let Some(t) = exif_imagetype(file) {
        return Some(image_type_to_mime_type(t).to_string());
    }
    let magic = read_head(file, 12)?;
    let mut mime = None;
    if magic.starts_with(b"RIFF") && magic.get(8..12) == Some(b"WEBP") {
        mime = Some("image/webp".to_string());
    }
    if magic.len() >= 12 && &magic[4..8] == b"ftyp" {
        let brand = &magic[8..12];
        if brand == b"avif" || brand == b"avis" {
            mime = Some("image/avif".into());
        } else if brand == b"heic" {
            mime = Some("image/heic".into());
        } else if brand == b"heif" {
            mime = Some("image/heif".into());
        } else if let Some(m) = crate::finfo::finfo_file(file).filter(|m| wp_is_heic_image_mime_type(m)) {
            mime = Some(m);
        }
    }
    mime
}

/// `wp_getimagesize( $filename [, &$image_info ] )` — `None` for `false`.
pub fn wp_getimagesize(_ctx: &Ctx, filename: &str, apps: Option<&mut ImageInfoApps>) -> Option<ImageSizeInfo> {
    let info = getimagesize(filename, apps);
    if let Some(i) = &info
        && !(i.width == 0 && i.height == 0)
    {
        return info;
    }
    let mime = wp_get_image_mime(filename)?;
    if mime == "image/webp" {
        let w = wp_get_webp_info(filename);
        if let (Some(width), Some(height)) = (w.width, w.height) {
            return Some(ImageSizeInfo {
                width,
                height,
                image_type: imagetype::WEBP,
                mime: "image/webp".into(),
                ..Default::default()
            });
        }
    }
    if mime == "image/avif" {
        let a = wp_get_avif_info(filename);
        if let (Some(width), Some(height)) = (a.width, a.height) {
            return Some(ImageSizeInfo {
                width,
                height,
                image_type: imagetype::AVIF,
                mime: "image/avif".into(),
                ..Default::default()
            });
        }
    }
    // HEIC sizes need Imagick in WordPress; WP_Image_Editor_GD cannot read them.
    None
}

/// The array returned by `wp_get_webp_info()`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WebpInfo {
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// `lossy`, `lossless`, `animated-alpha`.
    pub kind: Option<String>,
}

/// `wp_get_webp_info( $filename )`.
pub fn wp_get_webp_info(filename: &str) -> WebpInfo {
    let mut r = WebpInfo::default();
    if wp_get_image_mime(filename).as_deref() != Some("image/webp") {
        return r;
    }
    let Some(magic) = read_head(filename, 40) else { return r };
    if magic.len() < 40 {
        return r;
    }
    match &magic[12..16] {
        b"VP8 " => {
            r.width = Some((le16(&magic, 26).unwrap_or(0) & 0x3FFF) as i64);
            r.height = Some((le16(&magic, 28).unwrap_or(0) & 0x3FFF) as i64);
            r.kind = Some("lossy".into());
        }
        b"VP8L" => {
            let p: Vec<u32> = magic[21..25].iter().map(|&b| u32::from(b)).collect();
            r.width = Some((p[0] | ((p[1] & 0x3F) << 8)) as i64 + 1);
            r.height = Some((((p[1] & 0xC0) >> 6) | (p[2] << 2) | ((p[3] & 0x03) << 10)) as i64 + 1);
            r.kind = Some("lossless".into());
        }
        b"VP8X" => {
            let w = u32::from(magic[24]) | u32::from(magic[25]) << 8 | u32::from(magic[26]) << 16;
            let h = u32::from(magic[27]) | u32::from(magic[28]) << 8 | u32::from(magic[29]) << 16;
            r.width = Some(w as i64 + 1);
            r.height = Some(h as i64 + 1);
            r.kind = Some("animated-alpha".into());
        }
        _ => {}
    }
    r
}

/// The array returned by `wp_get_avif_info()`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AvifInfo {
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub bit_depth: Option<i64>,
    pub num_channels: Option<i64>,
}

/// `wp_get_avif_info( $filename )`.
pub fn wp_get_avif_info(filename: &str) -> AvifInfo {
    if wp_get_image_mime(filename).as_deref() != Some("image/avif") {
        return AvifInfo::default();
    }
    let Ok(data) = std::fs::read(filename) else { return AvifInfo::default() };
    match avif::features(&data) {
        Some(f) => AvifInfo {
            width: Some(f.width as i64),
            height: Some(f.height as i64),
            bit_depth: Some(f.bit_depth as i64),
            num_channels: Some(f.num_channels as i64),
        },
        None => AvifInfo::default(),
    }
}

/// A minimal libavifinfo port: ISOBMFF box walking for `ftyp`, `meta/pitm`,
/// `meta/iprp/ipco` (`ispe`, `pixi`, `auxC`) and `ipma`.
mod avif {
    pub struct Features {
        pub width: u32,
        pub height: u32,
        pub bit_depth: u32,
        pub num_channels: u32,
    }

    fn boxes(data: &[u8]) -> Vec<(&[u8], &[u8])> {
        let mut out = Vec::new();
        let mut o = 0usize;
        while o + 8 <= data.len() {
            let size = u32::from_be_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) as u64;
            let ty = &data[o + 4..o + 8];
            let (hdr, size) = if size == 1 {
                if o + 16 > data.len() {
                    break;
                }
                (16usize, u64::from_be_bytes(data[o + 8..o + 16].try_into().unwrap_or([0; 8])))
            } else if size == 0 {
                (8usize, (data.len() - o) as u64)
            } else {
                (8usize, size)
            };
            if size < hdr as u64 || o as u64 + size > data.len() as u64 {
                break;
            }
            out.push((ty, &data[o + hdr..o + size as usize]));
            o += size as usize;
        }
        out
    }

    /// `AvifInfoIdentify`: an `ftyp` box whose major or compatible brands include
    /// `avif` / `avis`.
    pub fn is_avif(data: &[u8]) -> bool {
        let Some((ty, body)) = boxes(data).into_iter().next() else { return false };
        if ty != b"ftyp" || body.len() < 8 {
            return false;
        }
        let brand_ok = |b: &[u8]| b == b"avif" || b == b"avis";
        if brand_ok(&body[0..4]) {
            return true;
        }
        body[8..].chunks(4).any(|c| c.len() == 4 && brand_ok(c))
    }

    pub fn features(data: &[u8]) -> Option<Features> {
        if !is_avif(data) {
            return None;
        }
        let top = boxes(data);
        let meta = top.iter().find(|(t, _)| *t == b"meta")?.1;
        let meta = meta.get(4..)?; // full box
        let children = boxes(meta);
        let primary: u32 = children
            .iter()
            .find(|(t, _)| *t == b"pitm")
            .and_then(|(_, b)| {
                let version = *b.first()?;
                if version == 0 {
                    Some(u32::from(u16::from_be_bytes([*b.get(4)?, *b.get(5)?])))
                } else {
                    Some(u32::from_be_bytes(b.get(4..8)?.try_into().ok()?))
                }
            })
            .unwrap_or(1);
        let iprp = children.iter().find(|(t, _)| *t == b"iprp")?.1;
        let iprp_children = boxes(iprp);
        let ipco = iprp_children.iter().find(|(t, _)| *t == b"ipco")?.1;
        let props = boxes(ipco);
        // ipma: which properties belong to the primary item.
        let mut assoc: Vec<usize> = Vec::new();
        if let Some((_, ipma)) = iprp_children.iter().find(|(t, _)| *t == b"ipma") {
            let version = *ipma.first()?;
            let flags = u32::from(ipma[3]);
            let count = u32::from_be_bytes(ipma.get(4..8)?.try_into().ok()?);
            let mut o = 8usize;
            for _ in 0..count {
                let item = if version < 1 {
                    let v = u32::from(u16::from_be_bytes([*ipma.get(o)?, *ipma.get(o + 1)?]));
                    o += 2;
                    v
                } else {
                    let v = u32::from_be_bytes(ipma.get(o..o + 4)?.try_into().ok()?);
                    o += 4;
                    v
                };
                let n = *ipma.get(o)? as usize;
                o += 1;
                for _ in 0..n {
                    let idx = if flags & 1 != 0 {
                        let v = u16::from_be_bytes([*ipma.get(o)?, *ipma.get(o + 1)?]) & 0x7fff;
                        o += 2;
                        v as usize
                    } else {
                        let v = *ipma.get(o)? & 0x7f;
                        o += 1;
                        v as usize
                    };
                    if item == primary && idx > 0 {
                        assoc.push(idx - 1);
                    }
                }
            }
        }
        let candidates: Vec<usize> = if assoc.is_empty() { (0..props.len()).collect() } else { assoc };
        let (mut w, mut h, mut depth, mut channels) = (None, None, None, None);
        for i in candidates {
            let Some((ty, body)) = props.get(i) else { continue };
            match *ty {
                b"ispe" if w.is_none() => {
                    w = Some(u32::from_be_bytes(body.get(4..8)?.try_into().ok()?));
                    h = Some(u32::from_be_bytes(body.get(8..12)?.try_into().ok()?));
                }
                b"pixi" if depth.is_none() => {
                    let n = *body.get(4)?;
                    channels = Some(u32::from(n));
                    depth = Some(u32::from(*body.get(5)?));
                }
                _ => {}
            }
        }
        Some(Features { width: w?, height: h?, bit_depth: depth.unwrap_or(8), num_channels: channels.unwrap_or(3) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types() {
        assert_eq!(php_getimagetype(b"GIF89a\x01\x00\x01\x00\x80"), imagetype::GIF);
        assert_eq!(php_getimagetype(b"\xff\xd8\xff\xe0"), imagetype::JPEG);
        assert_eq!(php_getimagetype(b"RIFF\0\0\0\0WEBPVP8 "), imagetype::WEBP);
        assert_eq!(php_getimagetype(b"RIFF\0\0\0\0WAVEfmt "), imagetype::UNKNOWN);
        assert_eq!(php_getimagetype(b"hello world text\n"), imagetype::UNKNOWN);
        let g = getimagesize_bytes(b"GIF89a\x03\x00\x05\x00\x80\x00\x00", None).unwrap();
        assert_eq!((g.width, g.height, g.bits, g.mime.as_str()), (3, 5, Some(1), "image/gif"));
    }
}
