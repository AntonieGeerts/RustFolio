//! Differential tests for the getID3 port: `wp_read_audio_metadata()` /
//! `wp_read_video_metadata()` on the checked-in fixtures and on files generated with ffmpeg
//! (MP3 CBR/VBR/no-Xing/MPEG-2/mp2, ID3v2.3/2.4/ID3v1 tags, cover art, WAV variants incl.
//! MP3-in-WAVE, FLAC, Ogg Vorbis/Opus incl. multi-page comments and cover art, MP4/MOV/M4A
//! variants incl. iTunes cover art).
mod support;

use std::process::{Command, Stdio};
use support::*;

fn fixtures() -> String {
    format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR"))
}

fn ffmpeg(args: &[&str]) -> bool {
    Command::new("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y"]).args(args).stdout(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Standard base64 (for Vorbis picture comments).
fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Generate the extra test files (skipped silently when ffmpeg is missing).
fn generate(dir: &str) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    let sine = |d: &str, f: &str| format!("sine=frequency={f}:duration={d}");
    let cover = format!("{dir}/cover.png");
    std::fs::write(&cover, make_png(40, 30, false)).unwrap();
    let mut add = |name: &str, kind: &'static str, args: Vec<String>| {
        let path = format!("{dir}/{name}");
        let mut a: Vec<&str> = args.iter().map(String::as_str).collect();
        a.push(&path);
        if ffmpeg(&a) {
            out.push((path, kind));
        }
    };
    let lavfi = |s: String| vec!["-f".to_string(), "lavfi".into(), "-i".into(), s];
    let with = |mut v: Vec<String>, more: &[&str]| {
        v.extend(more.iter().map(|s| s.to_string()));
        v
    };
    add("raw-cbr.mp3", "audio", with(lavfi(sine("3", "440")), &["-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "0", "-id3v2_version", "0"]));
    add("raw-vbr.mp3", "audio", with(lavfi(sine("4", "330")), &["-c:a", "libmp3lame", "-q:a", "2", "-write_xing", "0", "-id3v2_version", "0"]));
    add("mono22.mp3", "audio", with(lavfi(sine("2", "300")), &["-ar", "22050", "-ac", "1", "-c:a", "libmp3lame", "-q:a", "5"]));
    add("lame-cbr.mp3", "audio", with(lavfi(sine("2", "500")), &["-c:a", "libmp3lame", "-b:a", "192k"]));
    add(
        "tags23.mp3",
        "audio",
        with(
            lavfi(sine("2", "600")),
            &[
                "-c:a", "libmp3lame", "-b:a", "96k", "-id3v2_version", "3", "-write_id3v1", "1",
                "-metadata", "title=Caf\u{e9} \u{2014} Ol\u{e9}", "-metadata", "artist=AC/DC", "-metadata", "album=Back",
                "-metadata", "track=3/12", "-metadata", "genre=Rock/Pop", "-metadata", "date=1999-05-01",
                "-metadata", "comment=A comment", "-metadata", "lyrics=Some lyrics", "-metadata", "composer=Me",
            ],
        ),
    );
    add(
        "tags24.mp3",
        "audio",
        with(lavfi(sine("2", "650")), &["-c:a", "libmp3lame", "-b:a", "64k", "-id3v2_version", "4", "-metadata", "title=\u{65e5}\u{672c}", "-metadata", "genre=17", "-metadata", "date=2020", "-metadata", "copyright=(c) me", "-metadata", "TXXX=custom"]),
    );
    add("v1only.mp3", "audio", with(lavfi(sine("2", "700")), &["-c:a", "libmp3lame", "-b:a", "128k", "-id3v2_version", "0", "-write_id3v1", "1", "-metadata", "title=Only v1", "-metadata", "genre=Blues", "-metadata", "track=7"]));
    {
        let mut a = lavfi(sine("2", "800"));
        a.extend(["-i", &cover, "-map", "0:a", "-map", "1", "-c:a", "libmp3lame", "-b:a", "128k", "-c:v", "png", "-id3v2_version", "3", "-metadata", "title=With cover"].iter().map(|s| s.to_string()));
        add("cover.mp3", "audio", a);
    }
    add("layer2.mp2", "audio", with(lavfi(sine("2", "440")), &["-c:a", "mp2", "-b:a", "192k"]));
    add("u8.wav", "audio", with(lavfi(sine("1", "440")), &["-ac", "1", "-ar", "8000", "-c:a", "pcm_u8"]));
    add("s24.wav", "audio", with(lavfi(sine("1", "440")), &["-ac", "2", "-ar", "48000", "-c:a", "pcm_s24le"]));
    add("f32.wav", "audio", with(lavfi(sine("1", "440")), &["-ac", "1", "-c:a", "pcm_f32le"]));
    add("info.wav", "audio", with(lavfi(sine("1", "440")), &["-c:a", "pcm_s16le", "-metadata", "title=Wave title", "-metadata", "artist=Someone"]));
    add("surround.wav", "audio", with(lavfi(sine("1", "440")), &["-af", "pan=5.1|c0=c0|c1=c0|c2=c0|c3=c0|c4=c0|c5=c0", "-c:a", "pcm_s16le"]));
    add("hi.flac", "audio", with(lavfi(sine("2", "440")), &["-ac", "2", "-ar", "96000", "-sample_fmt", "s32", "-c:a", "flac", "-metadata", "title=Flac"]));
    {
        let mut a = lavfi(sine("1", "440"));
        a.extend(["-i", &cover, "-map", "0:a", "-map", "1", "-c:a", "flac", "-c:v", "png", "-disposition:v", "attached_pic"].iter().map(|s| s.to_string()));
        add("cover.flac", "audio", a);
    }
    add("mp3.wav", "audio", with(lavfi(sine("1", "440")), &["-c:a", "libmp3lame", "-b:a", "128k", "-f", "wav"]));
    add("tone.ogg", "audio", with(lavfi(sine("1", "440")), &["-c:a", "libvorbis"]));
    add("stereo.ogg", "audio", with(lavfi(sine("2", "440")), &["-ac", "2", "-ar", "48000", "-c:a", "libvorbis", "-b:a", "128k", "-metadata", "title=Vorbis"]));
    let long_comment = format!("comment={}", "x".repeat(70_000));
    add("longtags.ogg", "audio", with(lavfi(sine("1", "440")), &["-c:a", "libvorbis", "-metadata", &long_comment]));
    {
        // Vorbis comments carrying a FLAC picture block / a legacy COVERART image.
        let png = make_png(40, 30, false);
        let mut block = Vec::new();
        block.extend(3u32.to_be_bytes());
        block.extend((b"image/png".len() as u32).to_be_bytes());
        block.extend(b"image/png");
        block.extend(0u32.to_be_bytes());
        for v in [40u32, 30, 24, 0, png.len() as u32] {
            block.extend(v.to_be_bytes());
        }
        block.extend(&png);
        let picture = format!("METADATA_BLOCK_PICTURE={}", base64(&block));
        add("picture.ogg", "audio", with(lavfi(sine("1", "440")), &["-c:a", "libvorbis", "-metadata", &picture]));
        let coverart = format!("COVERART={}", base64(&png));
        add("coverart.ogg", "audio", with(lavfi(sine("1", "440")), &["-c:a", "libvorbis", "-metadata", &coverart]));
    }
    add("voice.opus.ogg", "audio", with(lavfi(sine("2", "440")), &["-c:a", "libopus", "-b:a", "48k", "-f", "ogg"]));
    // QuickTime / MP4 variants.
    let testsrc = |d: &str| vec!["-f".to_string(), "lavfi".into(), "-i".into(), format!("testsrc=duration={d}:size=160x120:rate=25")];
    add("faststart.mp4", "video", with(testsrc("2"), &["-f", "lavfi", "-i", &sine("2", "440"), "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-movflags", "+faststart"]));
    add("noaudio.mp4", "video", with(testsrc("1"), &["-c:v", "libx264", "-pix_fmt", "yuv420p"]));
    add("mpeg4.mov", "video", with(testsrc("1"), &["-f", "lavfi", "-i", &sine("1", "440"), "-c:v", "mpeg4", "-c:a", "pcm_s16le", "-shortest"]));
    add("mpeg4.mp4", "video", with(testsrc("1"), &["-c:v", "mpeg4", "-f", "mp4"]));
    add("mp3audio.mp4", "video", with(testsrc("1"), &["-f", "lavfi", "-i", &sine("1", "440"), "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "libmp3lame", "-shortest"]));
    add("aac.m4a", "audio", with(lavfi(sine("2", "440")), &["-ac", "2", "-c:a", "aac", "-b:a", "96k", "-metadata", "title=M4A"]));
    {
        let mut a = lavfi(sine("1", "440"));
        a.extend(["-i", &cover, "-map", "0:a", "-map", "1", "-c:a", "aac", "-c:v", "png", "-disposition:v", "attached_pic", "-f", "ipod"].iter().map(|s| s.to_string()));
        add("cover.m4a", "audio", a);
    }
    out
}

/// Patch the encoder string of an ffmpeg Xing frame into a LAME tag ("LAME3.100").
fn make_lame_tagged(src: &str, dst: &str) -> bool {
    let Ok(mut b) = std::fs::read(src) else { return false };
    let Some(p) = b.windows(4).position(|w| w == b"Info" || w == b"Xing") else { return false };
    if b.len() < p + 129 || &b[p + 120..p + 124] != b"Lavc" {
        return false;
    }
    b[p + 120..p + 129].copy_from_slice(b"LAME3.100");
    std::fs::write(dst, b).is_ok()
}

/// Same keys in the same order, same types; floats compared to 1e-12 (serde_json's float
/// parsing is not exact to the last bit).
fn same(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value::*;
    match (a, b) {
        (Object(x), Object(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|((ka, va), (kb, vb))| ka == kb && same(va, vb)),
        (Array(x), Array(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| same(p, q)),
        (Number(x), Number(y)) if x.is_f64() && y.is_f64() => {
            let (p, q) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            (p - q).abs() <= 1e-12 * p.abs().max(q.abs())
        }
        _ => a == b,
    }
}

#[test]
fn read_audio_video_metadata_matches_php() {
    if !available() {
        return;
    }
    let rs_db = "rf_test_media_getid3_rs";
    let php_db = "rf_test_media_getid3_php";
    let rs_dir = temp_dir("getid3-rs");
    let php_dir = temp_dir("getid3-php");
    let gen_dir = temp_dir("getid3-gen");
    drop(clone_db(php_db, &php_dir));
    let app = build_app(clone_db(rs_db, &rs_dir), |_| {});

    let mut files: Vec<(String, &str)> = ["cbr.mp3", "vbr.mp3", "tone.wav", "song.flac", "song.m4a", "song.ogg"].iter().map(|f| (format!("{}/{f}", fixtures()), "audio")).collect();
    files.push((format!("{}/clip.mp4", fixtures()), "video"));
    files.push((format!("{}/song.m4a", fixtures()), "video"));
    files.extend(generate(&gen_dir));
    for (src, name) in [("lame-cbr.mp3", "lametag-cbr.mp3"), ("mono22.mp3", "lametag-vbr.mp3")] {
        let dst = format!("{gen_dir}/{name}");
        if make_lame_tagged(&format!("{gen_dir}/{src}"), &dst) {
            files.push((dst, "audio"));
        }
    }
    // A file getID3 cannot identify and a truncated MP3.
    let junk = format!("{gen_dir}/junk.mp4");
    std::fs::write(&junk, b"this is not a media file at all").unwrap();
    files.push((junk, "video"));
    if let Ok(b) = std::fs::read(format!("{}/cbr.mp3", fixtures())) {
        let cut = format!("{gen_dir}/cut.mp3");
        std::fs::write(&cut, &b[..b.len() / 3]).unwrap();
        files.push((cut, "audio"));
    }

    let code = files
        .iter()
        .map(|(f, kind)| format!("$m = wp_read_{kind}_metadata('{f}'); if (is_array($m) && isset($m['image']['data'])) unset($m['image']['data']); $o[] = $m;"))
        .collect::<Vec<_>>()
        .join("");
    let php = php_json(php_db, &format!("require_once ABSPATH.'wp-admin/includes/media.php'; require_once ABSPATH.'wp-admin/includes/image.php'; $o = array(); {code} echo json_encode($o, JSON_INVALID_UTF8_SUBSTITUTE | JSON_PRESERVE_ZERO_FRACTION);"));
    let php = php.as_array().unwrap().clone();

    let ctx = ctx(&app, "/", 1);
    let mut failures = Vec::new();
    for (i, (f, kind)) in files.iter().enumerate() {
        let rs = if *kind == "audio" { rf_media::admin_image::wp_read_audio_metadata(&ctx, f) } else { rf_media::admin_image::wp_read_video_metadata(&ctx, f) };
        let rs = rs.map(rf_core::Value::Object).unwrap_or(rf_core::Value::Bool(false));
        if !same(&rs, &php[i]) {
            let (ph, rs) = (serde_json::to_string(&php[i]).unwrap(), serde_json::to_string(&rs).unwrap());
            failures.push(format!("{kind} {f}\n  php: {ph}\n  rs:  {rs}"));
        }
    }
    eprintln!("{} files compared", files.len());
    if std::env::var_os("RF_GETID3_VERBOSE").is_some() {
        for (i, (f, _)) in files.iter().enumerate() {
            eprintln!("{f}: {}", serde_json::to_string(&php[i]).unwrap());
        }
    }
    assert!(failures.is_empty(), "{} mismatches:\n{}", failures.len(), failures.join("\n"));
}
