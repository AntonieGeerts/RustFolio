//! Image metadata: `exif_read_data()` / `iptcparse()` emulation (kamadak-exif + an IPTC
//! IIM parser), and wp-admin/includes/image.php `wp_read_image_metadata()`,
//! `wp_get_image_alttext()`, `wp_exif_frac2dec()`, `wp_exif_date2ts()`.

use crate::imagesize::imagetype::{JPEG as IMAGETYPE_JPEG, TIFF_II as IMAGETYPE_TIFF_II, TIFF_MM as IMAGETYPE_TIFF_MM};
use crate::imagesize::{ImageInfoApps, wp_getimagesize};
use crate::php;
use indexmap::IndexMap;
use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Value, json};

/// `iptcparse( $iptcblock )` — `"2#105"` → values.
pub fn iptcparse(buf: &[u8]) -> Option<IndexMap<String, Vec<Vec<u8>>>> {
    let len = buf.len();
    let mut inx = 0usize;
    // Find the first IIM tag.
    while inx < len {
        if buf[inx] == 0x1c && inx + 1 < len && (buf[inx + 1] == 0x01 || buf[inx + 1] == 0x02) {
            break;
        }
        inx += 1;
    }
    let mut out: IndexMap<String, Vec<Vec<u8>>> = IndexMap::new();
    while inx < len {
        if buf[inx] != 0x1c {
            break;
        }
        inx += 1;
        if inx + 4 >= len {
            break;
        }
        let dataset = buf[inx];
        let recnum = buf[inx + 1];
        inx += 2;
        let sz: usize;
        if buf[inx] & 0x80 != 0 {
            if inx + 6 >= len {
                break;
            }
            sz = u32::from_be_bytes([buf[inx + 2], buf[inx + 3], buf[inx + 4], buf[inx + 5]]) as usize;
            inx += 6;
        } else {
            sz = u16::from_be_bytes([buf[inx], buf[inx + 1]]) as usize;
            inx += 2;
        }
        if sz > len || inx + sz > len {
            break;
        }
        out.entry(format!("{dataset}#{recnum:03}")).or_default().push(buf[inx..inx + sz].to_vec());
        inx += sz;
    }
    if out.is_empty() { None } else { Some(out) }
}

fn rational(n: i64, d: i64) -> Value {
    json!(format!("{n}/{d}"))
}

fn exif_value(v: &exif::Value) -> Option<Value> {
    use exif::Value as V;
    let many = |mut items: Vec<Value>| -> Option<Value> {
        match items.len() {
            0 => None,
            1 => items.pop(),
            _ => Some(Value::Array(items)),
        }
    };
    match v {
        V::Ascii(parts) => {
            let s: Vec<u8> = parts.first().cloned().unwrap_or_default();
            Some(json!(php::bytes_to_string(&s)))
        }
        V::Byte(b) => many(b.iter().map(|x| json!(x)).collect()),
        V::Short(s) => many(s.iter().map(|x| json!(x)).collect()),
        V::Long(s) => many(s.iter().map(|x| json!(x)).collect()),
        V::SShort(s) => many(s.iter().map(|x| json!(x)).collect()),
        V::SLong(s) => many(s.iter().map(|x| json!(x)).collect()),
        V::SByte(s) => many(s.iter().map(|x| json!(x)).collect()),
        V::Rational(r) => many(r.iter().map(|x| rational(i64::from(x.num), i64::from(x.denom))).collect()),
        V::SRational(r) => many(r.iter().map(|x| rational(i64::from(x.num), i64::from(x.denom))).collect()),
        V::Float(f) => many(f.iter().map(|x| json!(f64::from(*x))).collect()),
        V::Double(f) => many(f.iter().map(|x| json!(x)).collect()),
        V::Undefined(b, _) => Some(json!(php::bytes_to_string(b))),
        V::Unknown(..) => None,
    }
}

fn tag_name(number: u16) -> Option<&'static str> {
    Some(match number {
        0x010e => "ImageDescription",
        0x010f => "Make",
        0x0110 => "Model",
        0x0112 => "Orientation",
        0x011a => "XResolution",
        0x011b => "YResolution",
        0x0128 => "ResolutionUnit",
        0x0131 => "Software",
        0x0132 => "DateTime",
        0x013b => "Artist",
        0x0213 => "YCbCrPositioning",
        0x8298 => "Copyright",
        0x829a => "ExposureTime",
        0x829d => "FNumber",
        0x8822 => "ExposureProgram",
        0x8827 => "ISOSpeedRatings",
        0x9000 => "ExifVersion",
        0x9003 => "DateTimeOriginal",
        0x9004 => "DateTimeDigitized",
        0x9201 => "ShutterSpeedValue",
        0x9202 => "ApertureValue",
        0x9204 => "ExposureBiasValue",
        0x9205 => "MaxApertureValue",
        0x9207 => "MeteringMode",
        0x9209 => "Flash",
        0x920a => "FocalLength",
        0x9286 => "UserComment",
        0x9c9b => "Title",
        0x9c9c => "Comments",
        0x9c9d => "Author",
        0x9c9e => "Keywords",
        0x9c9f => "Subject",
        0xa001 => "ColorSpace",
        0xa002 => "ExifImageWidth",
        0xa003 => "ExifImageLength",
        0xa405 => "FocalLengthIn35mmFilm",
        0xa434 => "UndefinedTag:0xA434",
        _ => return None,
    })
}

fn decode_ucs2le(b: &[u8]) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units)
}

fn user_comment(b: &[u8]) -> String {
    if b.len() < 8 {
        return php::bytes_to_string(b);
    }
    let (code, rest) = b.split_at(8);
    let s = if code.starts_with(b"UNICODE") {
        let be = rest.first() == Some(&0);
        let units: Vec<u16> =
            rest.as_chunks::<2>().0.iter().map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
        String::from_utf16_lossy(&units)
    } else {
        php::bytes_to_string(rest)
    };
    s.trim_end_matches(['\0', ' ']).to_string()
}

/// `exif_read_data( $file )` for the top-level (IFD0 + Exif IFD) tags WordPress reads, plus
/// `COMPUTED.UserComment`. Rationals are `"num/den"` strings like PHP; tags with one value
/// are scalars. `None` when the file has no readable Exif data.
pub fn exif_read_data(file: &str) -> Option<Map<String, Value>> {
    let f = std::fs::File::open(file).ok()?;
    let mut r = std::io::BufReader::new(f);
    let ex = exif::Reader::new().read_from_container(&mut r).ok()?;
    let mut out = Map::new();
    let mut computed = Map::new();
    for field in ex.fields() {
        if field.ifd_num != exif::In::PRIMARY {
            continue;
        }
        let num = field.tag.number();
        let Some(name) = tag_name(num) else { continue };
        match num {
            0x9286 => {
                if let exif::Value::Undefined(b, _) = &field.value {
                    computed.insert("UserComment".into(), json!(user_comment(b)));
                    out.insert(name.into(), json!(php::bytes_to_string(b)));
                }
            }
            0x9c9b..=0x9c9f => {
                if let exif::Value::Byte(b) = &field.value {
                    out.insert(name.into(), json!(decode_ucs2le(b)));
                }
            }
            _ => {
                if let Some(v) = exif_value(&field.value) {
                    out.insert(name.into(), v);
                }
            }
        }
    }
    if !computed.is_empty() {
        out.insert("COMPUTED".into(), Value::Object(computed));
    }
    Some(out)
}

/// `exif_read_data( $file )['Orientation']` (used by `maybe_exif_rotate()`).
pub fn exif_orientation(file: &str) -> Option<i64> {
    exif_read_data(file)?.get("Orientation").map(rf_core::php::value_intval).filter(|o| *o != 0)
}

/// `wp_exif_frac2dec( $str )`.
pub fn wp_exif_frac2dec(v: &Value) -> Value {
    match v {
        Value::Number(_) => v.clone(),
        Value::String(s) => {
            if s.matches('/').count() != 1 {
                if rf_core::php::is_numeric(s) {
                    return php::num_value(rf_core::php::floatval(s)).as_f64().map(|f| json!(f)).unwrap_or(json!(0));
                }
                return json!(0);
            }
            let (n, d) = s.split_once('/').unwrap_or(("", ""));
            if !rf_core::php::is_numeric(n) || !rf_core::php::is_numeric(d) {
                return json!(0);
            }
            let (nf, df) = (rf_core::php::floatval(n), rf_core::php::floatval(d));
            if df == 0.0 {
                return json!(0);
            }
            php::div(nf, df)
        }
        _ => json!(0),
    }
}

fn strtotime_ymdhis(s: &str) -> Option<i64> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    rf_l10n::strtotime(s, now)
}

/// `wp_exif_date2ts( $str )` — `None` for `false`.
pub fn wp_exif_date2ts(s: &str) -> Option<i64> {
    let s = s.trim();
    let (date, time) = s.split_once(' ').unwrap_or((s, ""));
    let mut p = date.split(':');
    let (y, m, d) = (p.next().unwrap_or(""), p.next().unwrap_or(""), p.next().unwrap_or(""));
    strtotime_ymdhis(&format!("{y}-{m}-{d} {time}"))
}

/// `strtotime( $iptc['2#055'][0] . ' ' . $iptc['2#060'][0] )`.
fn iptc_date_ts(date: &str, time: &str) -> Value {
    strtotime_ymdhis(&format!("{date} {time}")).map(|t| json!(t)).unwrap_or(Value::Bool(false))
}

/// `wp_get_image_alttext( $file )` — the XMP `Iptc4xmpCore:AltTextAccessibility` value
/// for the site locale.
pub fn wp_get_image_alttext(ctx: &Ctx, file: &str) -> String {
    let Ok(data) = std::fs::read(file) else { return String::new() };
    let find = |needle: &[u8]| data.windows(needle.len()).position(|w| w == needle);
    let (Some(start), Some(end)) = (find(b"<x:xmpmeta"), find(b"</x:xmpmeta>")) else { return String::new() };
    if end < start {
        return String::new();
    }
    let xmp = String::from_utf8_lossy(&data[start..end + 12]).into_owned();
    // Well-formedness check (DOMDocument::loadXML()).
    let mut rd = quick_xml::Reader::from_str(&xmp);
    loop {
        match rd.read_event() {
            Ok(quick_xml::events::Event::Eof) => break,
            Err(_) => return String::new(),
            _ => {}
        }
    }
    static NODE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"(?s)<Iptc4xmpCore:AltTextAccessibility\b[^>]*>(.*?)</Iptc4xmpCore:AltTextAccessibility>").unwrap()
    });
    static LI: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r#"(?s)<rdf:li\b([^>]*)>(.*?)</rdf:li>"#).unwrap());
    static LANG: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r#"xml:lang\s*=\s*["']([^"']*)["']"#).unwrap());
    let Some(node) = NODE.captures(&xmp) else { return String::new() };
    let items: Vec<(String, String)> = LI
        .captures_iter(&node[1])
        .map(|c| {
            let lang = LANG.captures(&c[1]).map(|l| l[1].to_string()).unwrap_or_default();
            let text = quick_xml::escape::unescape(&c[2]).map(|t| t.into_owned()).unwrap_or_else(|_| c[2].to_string());
            (lang, text)
        })
        .collect();
    let locale = rf_l10n::get_locale(ctx);
    let short: String = locale.chars().take(2).collect();
    for want in [locale.as_str(), short.as_str(), "x-default"] {
        if let Some((_, t)) = items.iter().find(|(l, _)| l == want)
            && !t.is_empty()
            && t != "0"
        {
            return t.clone();
        }
    }
    String::new()
}

fn trim_bytes(b: &[u8]) -> String {
    php::bytes_to_string(b).trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']).to_string()
}

fn empty_str(s: &str) -> bool {
    s.is_empty() || s == "0"
}

/// `wp_read_image_metadata( $file )` — `None` for `false`. All values are strings (the
/// result goes through `wp_kses_post_deep()`), `keywords` is a list.
pub fn wp_read_image_metadata(ctx: &Ctx, file: &str) -> Option<Map<String, Value>> {
    if !std::path::Path::new(file).exists() {
        return None;
    }
    let mut apps = ImageInfoApps::new();
    let size = wp_getimagesize(ctx, file, Some(&mut apps))?;
    let image_type = size.image_type;
    let mut title = String::new();
    let mut caption = String::new();
    let mut credit = String::new();
    let mut copyright = String::new();
    let mut camera = String::new();
    let mut created: Value = json!(0);
    let mut aperture: Value = json!(0);
    let mut focal: Value = json!(0);
    let mut iso: Value = json!(0);
    let mut shutter: Value = json!(0);
    let mut orientation: Value = json!(0);
    let mut keywords: Vec<Value> = Vec::new();
    let mut iptc_v = Map::new();
    if let Some(app13) = apps.get("APP13") {
        let iptc = iptcparse(app13).unwrap_or_default();
        for (k, vals) in &iptc {
            iptc_v.insert(k.clone(), Value::Array(vals.iter().map(|v| json!(php::bytes_to_string(v))).collect()));
        }
        let first = |k: &str| iptc.get(k).and_then(|v| v.first()).filter(|v| !v.is_empty() && v.as_slice() != b"0");
        if let Some(v) = first("2#105") {
            title = trim_bytes(v);
        } else if let Some(v) = first("2#005") {
            title = trim_bytes(v);
        }
        if let Some(v) = first("2#120") {
            let ws = |b: &u8| matches!(*b, b' ' | b'\t' | b'\n' | b'\r' | 0 | 0x0b);
            let st = v.iter().position(|b| !ws(b)).unwrap_or(v.len());
            let en = v.iter().rposition(|b| !ws(b)).map(|i| i + 1).unwrap_or(st);
            let len = en.saturating_sub(st);
            let c = trim_bytes(v);
            if empty_str(&title) && len < 80 {
                title = c.clone();
            }
            caption = c;
        }
        if let Some(v) = first("2#110") {
            credit = trim_bytes(v);
        } else if let Some(v) = first("2#080") {
            credit = trim_bytes(v);
        }
        if let (Some(d), Some(t)) = (first("2#055"), first("2#060")) {
            created = iptc_date_ts(&php::bytes_to_string(d), &php::bytes_to_string(t));
        }
        if let Some(v) = first("2#116") {
            copyright = trim_bytes(v);
        }
        if first("2#025").is_some() {
            keywords = iptc.get("2#025").map(|v| v.iter().map(|k| json!(php::bytes_to_string(k))).collect()).unwrap_or_default();
        }
    }
    let alt = wp_get_image_alttext(ctx, file);
    let mut exif_v = Map::new();
    let types = apply_filters(ctx, "wp_read_image_metadata_types", json!([IMAGETYPE_JPEG, IMAGETYPE_TIFF_II, IMAGETYPE_TIFF_MM]), &[]);
    let types: Vec<i64> = types.as_array().map(|a| a.iter().map(rf_core::php::value_intval).collect()).unwrap_or_default();
    if types.contains(&image_type) {
        let exif = exif_read_data(file).unwrap_or_default();
        let gs = |k: &str| exif.get(k).filter(|v| truthy(v)).map(to_php_string);
        let desc = gs("ImageDescription").map(|s| s.trim().to_string()).unwrap_or_default();
        let ucomment = exif
            .get("COMPUTED")
            .and_then(|c| c.get("UserComment"))
            .filter(|v| truthy(v))
            .map(|v| to_php_string(v).trim().to_string())
            .unwrap_or_default();
        if !empty_str(&desc) {
            if empty_str(&title) && desc.len() < 80 {
                title = desc.clone();
            }
            if empty_str(&caption) && !empty_str(&ucomment) {
                caption = if !empty_str(&title) && desc == title {
                    ucomment.clone()
                } else if desc == ucomment {
                    desc.clone()
                } else {
                    format!("{desc} {ucomment}").trim().to_string()
                };
            }
            if empty_str(&caption) && !empty_str(&ucomment) {
                caption = ucomment.clone();
            }
            if empty_str(&caption) {
                caption = desc.clone();
            }
        } else if empty_str(&caption) && !empty_str(&ucomment) {
            caption = ucomment.clone();
            if empty_str(&title) && ucomment.len() < 80 {
                title = ucomment.trim().to_string();
            }
        } else if empty_str(&caption)
            && let Some(c) = gs("Comments")
        {
            caption = c.trim().to_string();
        }
        if empty_str(&credit) {
            if let Some(a) = gs("Artist") {
                credit = a.trim().to_string();
            } else if let Some(a) = gs("Author") {
                credit = a.trim().to_string();
            }
        }
        if empty_str(&copyright)
            && let Some(c) = gs("Copyright")
        {
            copyright = c.trim().to_string();
        }
        if let Some(f) = exif.get("FNumber").filter(|v| truthy(v) && !v.is_array() && !v.is_object()) {
            let d = wp_exif_frac2dec(f);
            aperture = json!(php::round_prec(d.as_f64().unwrap_or(0.0), 2));
        }
        if let Some(m) = gs("Model") {
            camera = m.trim().to_string();
        }
        if !truthy(&created)
            && let Some(d) = gs("DateTimeDigitized")
        {
            created = wp_exif_date2ts(&d).map(|t| json!(t)).unwrap_or(Value::Bool(false));
        }
        if let Some(f) = exif.get("FocalLength").filter(|v| truthy(v)) {
            focal = if f.is_array() { json!("Array") } else { json!(to_php_string(&wp_exif_frac2dec(f))) };
        }
        if let Some(i) = exif.get("ISOSpeedRatings").filter(|v| truthy(v)) {
            let v = match i {
                Value::Array(a) => a.first().cloned().unwrap_or(Value::Null),
                o => o.clone(),
            };
            iso = json!(to_php_string(&v).trim());
        }
        if let Some(e) = exif.get("ExposureTime").filter(|v| truthy(v)) {
            shutter = if e.is_array() { json!("Array") } else { json!(to_php_string(&wp_exif_frac2dec(e))) };
        }
        if let Some(o) = exif.get("Orientation").filter(|v| truthy(v)) {
            orientation = o.clone();
        }
        exif_v = exif;
    }
    let mut meta = Map::new();
    let s = |v: &Value| -> Value {
        match v {
            Value::Bool(false) | Value::Null => json!(""),
            Value::Bool(true) => json!("1"),
            other => json!(to_php_string(other)),
        }
    };
    meta.insert("aperture".into(), s(&aperture));
    meta.insert("credit".into(), json!(credit));
    meta.insert("camera".into(), json!(camera));
    meta.insert("caption".into(), json!(caption));
    meta.insert("created_timestamp".into(), s(&created));
    meta.insert("copyright".into(), json!(copyright));
    meta.insert("focal_length".into(), s(&focal));
    meta.insert("iso".into(), s(&iso));
    meta.insert("shutter_speed".into(), s(&shutter));
    meta.insert("title".into(), json!(title));
    meta.insert("orientation".into(), s(&orientation));
    meta.insert("keywords".into(), Value::Array(keywords));
    meta.insert("alt".into(), json!(alt));
    let meta = rf_formatting::kses::wp_kses_post_deep(ctx, &Value::Object(meta));
    let v = apply_filters(ctx, "wp_read_image_metadata", meta, &[json!(file), json!(image_type), Value::Object(iptc_v), Value::Object(exif_v)]);
    v.as_object().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frac() {
        assert_eq!(wp_exif_frac2dec(&json!("28/10")), json!(2.8));
        assert_eq!(wp_exif_frac2dec(&json!("50/1")), json!(50));
        assert_eq!(wp_exif_frac2dec(&json!("1/0")), json!(0));
        assert_eq!(wp_exif_frac2dec(&json!("abc")), json!(0));
        assert_eq!(wp_exif_date2ts("2023:10:15 14:25:30"), Some(1697379930));
        let mut b = vec![0x1c, 2, 105, 0, 5];
        b.extend_from_slice(b"Hello");
        b.extend_from_slice(&[0x1c, 2, 25, 0, 1, b'a', 0x1c, 2, 25, 0, 1, b'b']);
        let p = iptcparse(&b).unwrap();
        assert_eq!(p["2#105"], vec![b"Hello".to_vec()]);
        assert_eq!(p["2#025"].len(), 2);
    }
}
