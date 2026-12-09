//! `module.audio.flac.php` (`getid3_flac`).

use super::{Info, N, Picture, Src, be, le, sub, tail};
use serde_json::json;

/// `getid3_flac::Analyze()`.
pub(crate) fn analyze(src: &Src, info: &mut Info) -> Option<bool> {
    if src.read(info.avdataoffset, 4) != b"fLaC" {
        return Some(false);
    }
    info.fileformat = "flac".into();
    info.aset("dataformat", json!("flac"));
    info.aset("bitrate_mode", json!("vbr"));
    info.aset("lossless", json!(true));

    // parseMETAdata()
    let mut pos = info.avdataoffset + 4;
    let mut streaminfo: Option<(i64, i64, i64, i64)> = None;
    let mut vendor: Option<String> = None;
    let mut pictures: Vec<Picture> = Vec::new();
    loop {
        let block_offset = pos;
        let header = src.read(pos, 4);
        pos += header.len() as i64;
        let lbfbt = be(sub(&header, 0, 1));
        let last = lbfbt & 0x80 != 0;
        let block_type = lbfbt & 0x7F;
        let length = be(sub(&header, 1, 3));
        if block_offset + 4 + length > info.avdataend {
            break;
        }
        if length < 1 {
            // 'reserved' (type 7..126) is an error, the others are skipped.
            if block_type >= 7 {
                break;
            }
            if last {
                break;
            }
            continue;
        }
        if block_type == 6 {
            // parsePICTURE()
            let mut p = pos;
            let mut rd = |n: i64| {
                let v = src.read(p, n.max(0) as usize);
                p += v.len() as i64;
                v
            };
            let _typeid = be(&rd(4));
            let mime_len = be(&rd(4));
            let mime = rd(mime_len);
            let descr_len = be(&rd(4));
            if descr_len != 0 {
                rd(descr_len);
            }
            let _w = be(&rd(4));
            let _h = be(&rd(4));
            let _depth = be(&rd(4));
            let _colors = be(&rd(4));
            let datalength = be(&rd(4));
            let data = rd(datalength);
            pos = p;
            let has_data = !data.is_empty() && data != b"0";
            if has_data {
                pictures.push(Picture { has_data, image_mime: Some(String::from_utf8_lossy(&mime).into_owned()), image_width: None, image_height: None });
            }
        } else {
            let data = src.read(pos, length as usize);
            pos += data.len() as i64;
            match block_type {
                0 => {
                    // parseSTREAMINFO()
                    let packed = be(sub(&data, 10, 8)) as u64;
                    let sample_rate = (packed >> 44) as i64;
                    let channels = ((packed >> 41) & 0x07) as i64 + 1;
                    let bits = ((packed >> 36) & 0x1F) as i64 + 1;
                    let samples = (packed & 0x0F_FFFF_FFFF) as i64;
                    if sample_rate == 0 {
                        return Some(false);
                    }
                    streaminfo = Some((sample_rate, channels, bits, samples));
                    info.aset("bitrate_mode", json!("vbr"));
                    info.aset("sample_rate", json!(sample_rate));
                    info.aset("channels", json!(channels));
                    info.aset("bits_per_sample", json!(bits));
                    let playtime = N::I(samples).div(N::I(sample_rate));
                    info.playtime_seconds = Some(playtime);
                    if playtime.f() > 0.0 {
                        let br = N::I((info.avdataend - info.avdataoffset) * 8).div(playtime);
                        info.aset("bitrate", br.to_value());
                    }
                }
                4 => {
                    // parseVORBIS_COMMENT() → ParseVorbisComments(): only the vendor matters here.
                    let vlen = le(sub(&data, 0, 4)) as usize;
                    vendor = Some(String::from_utf8_lossy(sub(tail(&data, 4), 0, vlen)).into_owned());
                }
                _ => {}
            }
        }
        info.avdataoffset = pos;
        if last {
            break;
        }
    }
    if let Some(v) = vendor.filter(|v| !v.is_empty() && v != "0") {
        info.aset("encoder", json!(v.replace("reference ", "")));
    }
    info.comments_picture.extend(pictures);
    if let Some((_, _, bits, _)) = streaminfo {
        info.aset("bits_per_sample", json!(bits));
    }
    Some(true)
}
