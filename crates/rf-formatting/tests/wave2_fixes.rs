//! Fixes requested by the wave-2 crates, checked against PHP: `html_entity_decode`,
//! `strip_tags( $s, $allowed )` (PHP builtins, compared with the `php` CLI), the
//! `$shortcode_tags` table API, `is_admin()` from the request flags and https-migration.php
//! (compared with `wp-php`). Tests skip gracefully when PHP is unavailable.

use rf_core::{AppBuilder, Config, Ctx, Request, Value, json};
use rf_formatting::entities::{EntDocType, html_entity_decode, html_entity_decode_ex};
use rf_formatting::phpfn::{Quotes, strip_tags, strip_tags_allowed, strip_tags_allowed_list};
use rf_formatting::shortcodes::{self, ShortcodeTags};
use std::process::Command;

/// Runs `php -r <code>` with `input` (JSON) on stdin; `None` when PHP is unavailable.
fn php_json(code: &str, input: &Value) -> Option<Value> {
    let mut child = Command::new("php")
        .arg("-r")
        .arg(code)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    use std::io::Write;
    child
        .stdin
        .take()?
        .write_all(serde_json::to_string(input).ok()?.as_bytes())
        .ok()?;
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        eprintln!("php failed: {}", String::from_utf8_lossy(&out.stdout));
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

/// Runs PHP code inside WordPress (wp_eval); `None` when the oracle is unavailable.
fn wp_php(code: &str) -> Option<String> {
    if !std::path::Path::new(WP_PHP).exists() {
        return None;
    }
    let out = Command::new(WP_PHP).arg(code).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn entity_inputs() -> Vec<String> {
    let mut v: Vec<String> = [
        "plain", "&amp;", "&lt;b&gt;", "&quot;x&quot; &#039;y&#039; &#39; &apos;", "&#34;&#x22;",
        "&eacute;&Eacute;&nbsp;&euro;&hellip;&notin;&rarr;", "&amp", "&amp;amp;", "&&lt;", "&#65;&#x41;&#X41;&#x0x41;",
        "&#0;&#1;&#9;&#10;&#13;&#11;&#12;&#31;&#127;&#128;&#159;&#160;", "&#xD800;&#xDFFF;&#xFFFE;&#xFFFF;&#xFDD0;&#x10FFFF;&#x110000;",
        "&#99999999999999999999;", "&#;&#x;&#-1;&# 65;", "a&b", "&ab;", "&lt", "x&lt;", "&lt;", "&l;", "&a;b",
        "&NotNestedLessLess;&ngE;&nGt;&fjlig;&bne;", "&Tab;&NewLine;&excl;&lbrack;", "&AMP;&LT;&COPY;",
        "&sup2;&frac12;&thetasym;&upsih;&piv;&lang;&rang;", "&#x1F600;&#128512;", "&#65&#66;", "é&eacute;€",
        "&#x0D;&#xd;", "&#000065;&#x000041;", "&#65x;", "&amp;#65;",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // Every HTML 4.01 and HTML5 named reference (with semicolon).
    for (name, _) in rf_formatting::data::html5_entities_data::HTML5_NAMED_CHARACTER_REFERENCES {
        if name.ends_with(';') {
            v.push(format!("[&{name}]"));
        }
    }
    v
}

#[test]
fn html_entity_decode_matches_php() {
    let inputs = entity_inputs();
    let flags: [(&str, Quotes, EntDocType); 8] = [
        ("ENT_QUOTES|ENT_SUBSTITUTE|ENT_HTML401", Quotes::Both, EntDocType::Html401),
        ("ENT_QUOTES", Quotes::Both, EntDocType::Html401),
        ("ENT_COMPAT", Quotes::Double, EntDocType::Html401),
        ("ENT_NOQUOTES", Quotes::None, EntDocType::Html401),
        ("ENT_QUOTES|ENT_HTML5", Quotes::Both, EntDocType::Html5),
        ("ENT_NOQUOTES|ENT_HTML5", Quotes::None, EntDocType::Html5),
        ("ENT_QUOTES|ENT_XML1", Quotes::Both, EntDocType::Xml1),
        ("ENT_QUOTES|ENT_XHTML", Quotes::Both, EntDocType::Xhtml),
    ];
    let code = format!(
        "$in = json_decode(stream_get_contents(STDIN)); $out = []; foreach ([{}] as $f) {{ $r = []; foreach ($in as $s) $r[] = html_entity_decode($s, $f, 'UTF-8'); $out[] = $r; }} $out[] = array_map('html_entity_decode', $in); echo json_encode($out, JSON_INVALID_UTF8_SUBSTITUTE);",
        flags.iter().map(|f| f.0).collect::<Vec<_>>().join(",")
    );
    let Some(expected) = php_json(&code, &json!(inputs)) else {
        eprintln!("php unavailable; skipping");
        return;
    };
    let mut failures = 0;
    for (fi, (name, q, d)) in flags.iter().enumerate() {
        for (i, s) in inputs.iter().enumerate() {
            let want = expected[fi][i].as_str().unwrap_or_default();
            let got = html_entity_decode_ex(s, *q, *d);
            if got != want {
                failures += 1;
                if failures < 20 {
                    eprintln!("{name} {s:?}: got {got:?}, PHP {want:?}");
                }
            }
        }
    }
    for (i, s) in inputs.iter().enumerate() {
        assert_eq!(html_entity_decode(s), expected[flags.len()][i].as_str().unwrap(), "default flags {s:?}");
    }
    assert_eq!(failures, 0);
}

fn strip_cases() -> Vec<(&'static str, &'static str)> {
    vec![
        ("<a href=\"x\">link</a> <b>bold</b> <i>it</i>", "<a><b>"),
        ("<A HREF='x'>Link</A><B>b</B>", "<a><b>"),
        ("<br/><br /><BR><hr/>", "<br>"),
        ("<p>para</p><p class=\"x\">y</p>", "<p>"),
        ("<a title=\">\">x</a>", "<a>"),
        ("<a title='a\"b'>x</a>", "<a>"),
        ("<!-- c --><a>x</a><!-- <a> -->", "<a>"),
        ("<?php echo 1; ?><a>x</a>", "<a>"),
        ("<?xml version=\"1.0\"?><a>x</a>", "<a>"),
        ("<!DOCTYPE html><html><body>x</body></html>", "<html><body>"),
        ("a < b and c > d <a>x</a>", "<a>"),
        ("<a <b>>x</a>", "<a>"),
        ("<a\nhref=x>y</a>", "<a>"),
        ("<abbr>x</abbr><a>y</a>", "<a>"),
        ("<strong>x</strong><s>y</s>", "<strong>"),
        ("<a>x", "<a>"),
        ("<a href=\"unterminated>x", "<a>"),
        ("<script>alert(1)</script><b>z</b>", "<b>"),
        ("<img src=x onerror=1><b>z</b>", "<img>"),
        ("<a/b>x</a>", "<a/b>"),
        ("< a>x</a>", "<a>"),
        ("<a >x</ a>", "<a>"),
        ("<<a>>x", "<a>"),
        ("\0<a>\0x</a>", "<a>"),
        ("<a href='x'>1</a><span>2</span>", ""),
        ("<em>x</em>", "<EM>"),
        ("<a>x</a>", "a"),
        ("x <!DOCTYPE <a>> y", "<a>"),
    ]
}

#[test]
fn strip_tags_allowed_matches_php() {
    let cases = strip_cases();
    let input: Vec<Value> = cases.iter().map(|(s, a)| json!([s, a])).collect();
    let Some(expected) = php_json(
        "$in = json_decode(stream_get_contents(STDIN)); $o = []; foreach ($in as [$s, $a]) { $o[] = [strip_tags($s, $a), strip_tags($s)]; } echo json_encode($o);",
        &json!(input),
    ) else {
        eprintln!("php unavailable; skipping");
        return;
    };
    for (i, (s, a)) in cases.iter().enumerate() {
        assert_eq!(strip_tags_allowed(s, a), expected[i][0].as_str().unwrap(), "strip_tags({s:?}, {a:?})");
        assert_eq!(strip_tags(s), expected[i][1].as_str().unwrap(), "strip_tags({s:?})");
    }
    let Some(list) = php_json(
        "echo json_encode(strip_tags(json_decode(stream_get_contents(STDIN)), ['a', 'br']));",
        &json!("<a href=x>1</a><br/><b>2</b>"),
    ) else {
        return;
    };
    assert_eq!(strip_tags_allowed_list("<a href=x>1</a><br/><b>2</b>", &["a", "br"]), list.as_str().unwrap());
}

fn offline_ctx(path: &str) -> Ctx {
    let mut b = AppBuilder::new(Config::parse_wp_config("$table_prefix = 'wp_';", rf_core::testing::web_root()), None);
    rf_formatting::register(&mut b);
    Ctx::new(b.build(), Request::get(path))
}

#[test]
fn shortcode_tags_save_and_restore() {
    let ctx = offline_ctx("/");
    shortcodes::add_shortcode(&ctx, "a", |_, _, _, _| "A".into());
    shortcodes::add_shortcode(&ctx, "b", |_, _, _, _| "B".into());
    let cb = shortcodes::get_shortcode_callback(&ctx, "a").expect("callback");
    assert_eq!(cb(&ctx, &Default::default(), None, "a"), "A");
    // WP_Embed::run_shortcode(): back up, clear, run only [embed], restore.
    let orig = shortcodes::replace_shortcode_tags(&ctx, ShortcodeTags::new());
    shortcodes::add_shortcode(&ctx, "embed", |_, _, c, _| format!("E({})", c.unwrap_or("")));
    assert_eq!(shortcodes::do_shortcode(&ctx, "[a][embed]u[/embed][b]", true), "[a]E(u)[b]");
    shortcodes::set_shortcode_tags(&ctx, orig);
    assert_eq!(shortcodes::shortcode_tag_names(&ctx), vec!["a", "b"]);
    assert_eq!(shortcodes::do_shortcode(&ctx, "[a][embed]u[/embed][b]", false), "A[embed]u[/embed]B");
    assert_eq!(shortcodes::get_shortcode_tags(&ctx).len(), 2);
}

#[test]
fn is_admin_reads_request_flags() {
    use rf_formatting::util::is_admin;
    // Bootstrapped request: the flag wins over the path (load-styles.php is not WP_ADMIN,
    // admin-ajax.php is).
    let ctx = offline_ctx("/wp-admin/load-styles.php");
    ctx.env_mut().pagenow = "load-styles.php".into();
    assert!(!is_admin(&ctx));
    let ctx = offline_ctx("/");
    ctx.env_mut().pagenow = "index.php".into();
    ctx.env_mut().is_admin = true;
    assert!(is_admin(&ctx));
    // Bare Ctx (no bootstrap): derived from the path.
    assert!(is_admin(&offline_ctx("/wp-admin/edit.php")));
    assert!(!is_admin(&offline_ctx("/hello/")));
    // Admin-only display filters follow the flag: `term_name` runs wp_kses_data only in the admin.
    let ctx = offline_ctx("/");
    ctx.env_mut().pagenow = "index.php".into();
    let front = rf_core::hooks::apply_filters_str(&ctx, "term_name", "<b>x</b>", &[]);
    ctx.env_mut().is_admin = true;
    let admin = rf_core::hooks::apply_filters_str(&ctx, "term_name", "<b>x</b>", &[]);
    assert_eq!(front, "&lt;b&gt;x&lt;/b&gt;");
    assert_eq!(admin, "x");
}

fn https_ctx(home: &str, site: &str, required: &str) -> Ctx {
    let src = format!("define('WP_HOME','{home}');define('WP_SITEURL','{site}');$table_prefix = 'wp_';");
    let mut b = AppBuilder::new(Config::parse_wp_config(&src, rf_core::testing::web_root()), None);
    rf_formatting::register(&mut b);
    let required = required.to_string();
    b.hooks.add_filter("pre_option_https_migration_required", "t", 10, move |_, _, _| json!(required));
    Ctx::new(b.build(), Request::get("/"))
}

#[test]
fn https_migration_matches_php() {
    let content = "<a href=\"http://example.org/x\">x</a> {\"u\":\"http:\\/\\/example.org\\/y\"} http://example.org.evil http://other.org";
    let cases = [
        ("https://example.org", "https://example.org", "1"),
        ("https://example.org", "https://example.org", ""),
        ("https://example.org", "http://example.org", "1"),
        ("http://example.org", "http://example.org", "1"),
        ("https://example.org", "https://www.example.org", "1"),
        ("https://example.org/blog", "https://example.org/blog/wp", "1"),
    ];
    let mut php = String::new();
    for (home, site, req) in &cases {
        php.push_str(&format!(
            "$f=[ add_filter('pre_option_home', fn()=>'{home}'), add_filter('pre_option_siteurl', fn()=>'{site}'), add_filter('pre_option_https_migration_required', fn()=>'{req}') ]; $o[] = [ wp_is_using_https(), wp_should_replace_insecure_home_url(), apply_filters('the_content', {content:?}), apply_filters('widget_text_content', {content:?}), wp_replace_insecure_home_url({content:?}) ]; remove_all_filters('pre_option_home'); remove_all_filters('pre_option_siteurl'); remove_all_filters('pre_option_https_migration_required');",
            content = content
        ));
    }
    // the_content/widget_text_content run other filters too: only compare the plain function
    // and the predicates, plus check the hook is installed.
    let Some(out) = wp_php(&format!("$o=[]; {php} echo json_encode($o);")) else {
        eprintln!("wp-php unavailable; skipping");
        return;
    };
    let expected: Value = serde_json::from_str(out.trim()).expect("json");
    for (i, (home, site, req)) in cases.iter().enumerate() {
        let ctx = https_ctx(home, site, req);
        let e = &expected[i];
        assert_eq!(json!(rf_formatting::https::wp_is_using_https(&ctx)), e[0], "{home} {site}");
        assert_eq!(json!(rf_formatting::https::wp_should_replace_insecure_home_url(&ctx)), e[1], "{home} {site} {req}");
        assert_eq!(rf_formatting::https::wp_replace_insecure_home_url(&ctx, content), e[4].as_str().unwrap(), "{home} {site} {req}");
        assert!(rf_core::hooks::has_filter_id(&ctx, "the_content", "wp_replace_insecure_home_url").is_some());
        assert!(rf_core::hooks::has_filter_id(&ctx, "the_excerpt", "wp_replace_insecure_home_url").is_some());
        assert!(rf_core::hooks::has_filter_id(&ctx, "widget_text_content", "wp_replace_insecure_home_url").is_some());
    }
}
