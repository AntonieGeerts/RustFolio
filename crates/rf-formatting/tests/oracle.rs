//! Compares rf-formatting with outputs captured from the reference PHP WordPress 7.1.5
//! (`tests/fixtures/oracle.json`, generated with `wp-php`: each entry is
//! `[function, args, expected]`, where `expected` is a string or `{"json": value}`).

use rf_core::{App, AppBuilder, Config, Ctx, Value, json};
use rf_formatting::escape::{self, QuoteStyle};
use rf_formatting::kses::{self, AllowedHtml};
use rf_formatting::shortcodes::{self, ShortcodeAttrs, register_shortcode};
use rf_formatting::{autop, emoji, entities, sanitize, smilies, text, texturize, url};
use std::sync::Arc;

fn test_shortcode(_ctx: &Ctx, atts: &ShortcodeAttrs, content: Option<&str>, tag: &str) -> String {
    let mut s = String::new();
    for (k, v) in atts.iter() {
        s.push_str(&format!("{k}={v};"));
    }
    let c = match content {
        None => "N".to_string(),
        Some(c) => format!("({c})"),
    };
    format!("<{tag}{{{s}}}{c}>")
}

/// An offline app configured like the reference site (http://127.0.0.1:8082,
/// `use_smilies` on, same shortcode tags in the same order).
pub fn reference_like_app() -> Arc<App> {
    let src = "define('WP_HOME','http://127.0.0.1:8082');define('WP_SITEURL','http://127.0.0.1:8082');$table_prefix = 'wp_';";
    let cfg = Config::parse_wp_config(src, rf_core::testing::web_root());
    let mut b = AppBuilder::new(cfg, None);
    rf_formatting::register(&mut b);
    for t in [
        "wp_caption",
        "caption",
        "gallery",
        "playlist",
        "audio",
        "video",
        "embed",
        "t",
        "t-x",
        "t_x",
        "u",
    ] {
        register_shortcode(&mut b, t, test_shortcode);
    }
    b.hooks
        .add_filter("pre_option_use_smilies", "rf_test", 10, |_, _, _| {
            json!("1")
        });
    b.hooks
        .add_filter("pre_option_use_balanceTags", "rf_test", 10, |_, _, _| {
            json!("0")
        });
    b.build()
}

fn s(v: &Value) -> String {
    rf_core::php::to_php_string(v)
}
fn opt_s(v: &Value) -> Option<String> {
    if v.is_null() { None } else { Some(s(v)) }
}
fn b(v: &Value) -> bool {
    rf_core::php::truthy(v)
}
fn i(v: &Value) -> i64 {
    rf_core::php::value_intval(v)
}
fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(s).collect())
        .unwrap_or_default()
}
fn quote_style(v: &Value) -> QuoteStyle {
    match i(v) {
        0 => QuoteStyle::NoQuotes,
        2 => QuoteStyle::Compat,
        _ => QuoteStyle::Quotes,
    }
}
fn opt_json(o: Option<String>) -> Value {
    match o {
        Some(s) => json!(s),
        None => json!(false),
    }
}

/// Run one case; `None` when the function is unknown to this harness.
fn run(ctx: &Ctx, f: &str, a: &[Value]) -> Option<Value> {
    let str_ = |k: usize| a.get(k).map(s).unwrap_or_default();
    let r: Value = match f {
        "wpautop" => json!(autop::wpautop(&str_(0), b(&a[1]))),
        "shortcode_unautop" => json!(autop::shortcode_unautop(ctx, &str_(0))),
        "wptexturize" => json!(texturize::wptexturize(ctx, &str_(0))),
        "convert_chars" => json!(texturize::convert_chars(&str_(0))),
        "convert_invalid_entities" => json!(texturize::convert_invalid_entities(&str_(0))),
        "capital_P_dangit" => json!(texturize::capital_P_dangit(ctx, &str_(0))),
        "@filter" => {
            let tag = str_(0);
            let fname = str_(1);
            ctx.hooks.borrow_mut().remove_all(&tag, None);
            let cb: fn(&Ctx, &str) -> String = match fname.as_str() {
                "capital_P_dangit" => texturize::capital_P_dangit,
                "make_clickable" => text::make_clickable,
                _ => return None,
            };
            ctx.hooks
                .borrow_mut()
                .add_filter(&tag, &fname, 10, move |c, v, _| json!(cb(c, &s(&v))));
            let r = rf_core::hooks::apply_filters(ctx, &tag, json!(str_(2)), &[]);
            ctx.hooks.borrow_mut().remove_all(&tag, None);
            r
        }
        "esc_html" => json!(escape::esc_html(ctx, &str_(0))),
        "esc_attr" => json!(escape::esc_attr(ctx, &str_(0))),
        "esc_textarea" => json!(escape::esc_textarea(ctx, &str_(0))),
        "esc_js" => json!(escape::esc_js(ctx, &str_(0))),
        "esc_xml" => json!(escape::esc_xml(ctx, &str_(0))),
        "htmlentities2" => json!(escape::htmlentities2(&str_(0))),
        "tag_escape" => json!(escape::tag_escape(ctx, &str_(0))),
        "_wp_specialchars" => json!(escape::_wp_specialchars(
            &str_(0),
            quote_style(&a[1]),
            b(&a[3])
        )),
        "wp_specialchars_decode" => {
            json!(escape::wp_specialchars_decode(&str_(0), quote_style(&a[1])))
        }
        "esc_url" => json!(escape::esc_url(ctx, &str_(0))),
        "esc_url_raw" => json!(escape::esc_url_raw(ctx, &str_(0), None)),
        "format_to_edit" => json!(escape::format_to_edit(ctx, &str_(0), b(&a[1]))),
        "wp_check_invalid_utf8" => json!(escape::wp_check_invalid_utf8(&str_(0), b(&a[1]))),
        "wp_kses_post" => json!(kses::wp_kses_post(ctx, &str_(0))),
        "wp_kses_data" => json!(kses::wp_kses_data(ctx, &str_(0))),
        "wp_filter_nohtml_kses" => json!(kses::wp_filter_nohtml_kses(ctx, &str_(0))),
        "wp_kses" => json!(kses::wp_kses(
            ctx,
            &str_(0),
            AllowedHtml::Context(&str_(1)),
            &[]
        )),
        "wp_kses_bad_protocol" => {
            let p = strs(&a[1]);
            let p: Vec<&str> = p.iter().map(String::as_str).collect();
            json!(kses::wp_kses_bad_protocol(&str_(0), &p))
        }
        "wp_kses_normalize_entities" => json!(kses::wp_kses_normalize_entities(&str_(0), &str_(1))),
        "safecss_filter_attr" => json!(kses::safecss_filter_attr(ctx, &str_(0))),
        "wp_kses_one_attr" => json!(kses::wp_kses_one_attr(ctx, &str_(0), &str_(1))),
        "wp_kses_attr_parse" => match kses::wp_kses_attr_parse(&str_(0)) {
            Some(v) => json!(v),
            None => json!(false),
        },
        "wp_kses_hair" => {
            let p = escape::wp_allowed_protocols(ctx);
            let p: Vec<&str> = p.iter().map(String::as_str).collect();
            let attrs = kses::wp_kses_hair(ctx, &str_(0), &p);
            if attrs.is_empty() {
                json!([])
            } else {
                let mut m = rf_core::Map::new();
                for at in attrs {
                    m.insert(
                        at.name.clone(),
                        json!({"name": at.name, "value": at.value, "whole": at.whole, "vless": if at.vless { "y" } else { "n" }}),
                    );
                }
                Value::Object(m)
            }
        }
        "wp_pre_kses_less_than" => json!(kses::wp_pre_kses_less_than(ctx, &str_(0))),
        "sanitize_title" => json!(sanitize::sanitize_title(ctx, &str_(0), &str_(1), "save")),
        "sanitize_title_with_dashes" => json!(sanitize::sanitize_title_with_dashes(
            &str_(0),
            &str_(1),
            &str_(2)
        )),
        "sanitize_title_for_query" => json!(sanitize::sanitize_title_for_query(ctx, &str_(0))),
        "remove_accents" => json!(sanitize::remove_accents(ctx, &str_(0), Some(&str_(1)))),
        "sanitize_user" => json!(sanitize::sanitize_user(ctx, &str_(0), b(&a[1]))),
        "sanitize_key" => json!(sanitize::sanitize_key(ctx, &str_(0))),
        "sanitize_file_name" => json!(sanitize::sanitize_file_name(ctx, &str_(0))),
        "sanitize_html_class" => json!(sanitize::sanitize_html_class(ctx, &str_(0), &str_(1))),
        "sanitize_locale_name" => json!(sanitize::sanitize_locale_name(ctx, &str_(0))),
        "sanitize_email" => json!(sanitize::sanitize_email(ctx, &str_(0))),
        "is_email" => opt_json(sanitize::is_email(ctx, &str_(0))),
        "sanitize_text_field" => json!(sanitize::sanitize_text_field(ctx, &str_(0))),
        "sanitize_textarea_field" => json!(sanitize::sanitize_textarea_field(ctx, &str_(0))),
        "sanitize_mime_type" => json!(sanitize::sanitize_mime_type(ctx, &str_(0))),
        "sanitize_hex_color" => sanitize::sanitize_hex_color(&str_(0))
            .map(Value::String)
            .unwrap_or(Value::Null),
        "sanitize_hex_color_no_hash" => sanitize::sanitize_hex_color_no_hash(&str_(0))
            .map(Value::String)
            .unwrap_or(Value::Null),
        "maybe_hash_hex_color" => json!(sanitize::maybe_hash_hex_color(&str_(0))),
        "sanitize_sql_orderby" => opt_json(sanitize::sanitize_sql_orderby(&str_(0))),
        "sanitize_trackback_urls" => json!(sanitize::sanitize_trackback_urls(ctx, &str_(0))),
        "sanitize_option" => sanitize::sanitize_option(ctx, &str_(0), &a[1]),
        "make_clickable" => json!(text::make_clickable(ctx, &str_(0))),
        "wp_rel_nofollow" => json!(text::wp_rel_nofollow(ctx, &str_(0))),
        "wp_rel_ugc" => json!(text::wp_rel_ugc(ctx, &str_(0))),
        "wp_targeted_link_rel" => json!(text::wp_targeted_link_rel(ctx, &str_(0))),
        "force_balance_tags" => json!(text::force_balance_tags(&str_(0))),
        "wp_strip_all_tags" => json!(text::wp_strip_all_tags(&str_(0), b(&a[1]))),
        "normalize_whitespace" => json!(text::normalize_whitespace(&str_(0))),
        "wp_trim_words" => json!(text::wp_trim_words(
            ctx,
            &str_(0),
            i(&a[1]),
            opt_s(&a[2]).as_deref()
        )),
        "wp_html_excerpt" => json!(text::wp_html_excerpt(
            &str_(0),
            i(&a[1]) as usize,
            opt_s(&a[2]).as_deref()
        )),
        "zeroise" => json!(text::zeroise(&str_(0), i(&a[1]) as usize)),
        "backslashit" => json!(text::backslashit(&str_(0))),
        "trailingslashit" => json!(text::trailingslashit(&str_(0))),
        "untrailingslashit" => json!(text::untrailingslashit(&str_(0))),
        "wp_sprintf" => json!(text::wp_sprintf(ctx, &str_(0), &a[1..])),
        "wp_iso_descrambler" => json!(text::wp_iso_descrambler(&str_(0))),
        "human_time_diff" => json!(text::human_time_diff(ctx, i(&a[0]), Some(i(&a[1])))),
        "url_shorten" => json!(url::url_shorten(&str_(0), i(&a[1]) as usize)),
        "wp_make_link_relative" => json!(url::wp_make_link_relative(&str_(0))),
        "get_url_in_content" => opt_json(url::get_url_in_content(ctx, &str_(0))),
        "links_add_target" => {
            let t = strs(&a[2]);
            let t: Vec<&str> = t.iter().map(String::as_str).collect();
            json!(url::links_add_target(ctx, &str_(0), &str_(1), &t))
        }
        "links_add_base_url" => {
            let t = strs(&a[2]);
            let t: Vec<&str> = t.iter().map(String::as_str).collect();
            json!(url::links_add_base_url(ctx, &str_(0), &str_(1), &t))
        }
        "wp_basename" => json!(url::wp_basename(&str_(0), &str_(1))),
        "utf8_uri_encode" => json!(url::utf8_uri_encode(&str_(0), i(&a[1]) as usize, b(&a[2]))),
        "ent2ncr" => json!(entities::ent2ncr(ctx, &str_(0))),
        "convert_smilies" => json!(smilies::convert_smilies(ctx, &str_(0))),
        "wp_encode_emoji" => json!(emoji::wp_encode_emoji(&str_(0))),
        "wp_staticize_emoji" => json!(emoji::wp_staticize_emoji(ctx, &str_(0))),
        "do_shortcode" => json!(shortcodes::do_shortcode(ctx, &str_(0), b(&a[1]))),
        "strip_shortcodes" => json!(shortcodes::strip_shortcodes(ctx, &str_(0))),
        "has_shortcode" => json!(shortcodes::has_shortcode(ctx, &str_(0), &str_(1))),
        "shortcode_parse_atts" => shortcodes::shortcode_parse_atts(&str_(0)).to_value(),
        "get_shortcode_regex" => {
            let tags = if a[0].is_null() {
                None
            } else {
                Some(strs(&a[0]))
            };
            json!(shortcodes::get_shortcode_regex(ctx, tags.as_deref()))
        }
        "@apply" => {
            // default-filters.php chains (init has run: kses_init installed the kses filters).
            kses::kses_init(ctx);
            rf_core::hooks::apply_filters(ctx, &str_(0), json!(str_(1)), &[])
        }
        "wp_parse_str" => text::wp_parse_str(ctx, &str_(0)),
        "_wp_kses_sanitize_note_mention_classes" => {
            kses::kses_init(ctx);
            json!(kses::_wp_kses_sanitize_note_mention_classes(ctx, &str_(0)))
        }
        "wp_kses_allowed_html" => {
            if str_(0) == "explicit" {
                kses::wp_kses_allowed_html_explicit(ctx, &json!({"b": {"Class": true}}))
            } else {
                kses::wp_kses_allowed_html(ctx, &str_(0))
            }
        }
        "wp_check_filetype" => {
            let (ext, ty) =
                sanitize::wp_check_filetype(&str_(0), &sanitize::get_allowed_mime_types(ctx));
            json!({"ext": ext.map(Value::String).unwrap_or(json!(false)), "type": ty.map(Value::String).unwrap_or(json!(false))})
        }
        "get_allowed_mime_types" => json!(sanitize::get_allowed_mime_types(ctx)),
        "wp_get_mime_types" => json!(sanitize::wp_get_mime_types(ctx)),
        "wp_staticize_emoji_for_email" => emoji::wp_staticize_emoji_for_email(ctx, a[0].clone()),
        "stripslashes_deep" => text::stripslashes_deep(&a[0]),
        "urlencode_deep" => text::urlencode_deep(&a[0]),
        "rawurlencode_deep" => text::rawurlencode_deep(&a[0]),
        "urldecode_deep" => text::urldecode_deep(&a[0]),
        "wp_kses_attr" => {
            let p = escape::wp_allowed_protocols(ctx);
            let p: Vec<&str> = p.iter().map(String::as_str).collect();
            json!(kses::wp_kses_attr(
                ctx,
                &str_(0),
                &str_(1),
                AllowedHtml::Context(&str_(2)),
                &p
            ))
        }
        "esc_url_protocols" => {
            let p = strs(&a[1]);
            let p: Vec<&str> = p.iter().map(String::as_str).collect();
            json!(escape::esc_url_protocols(ctx, &str_(0), &p))
        }
        "shortcode_atts" => shortcodes::shortcode_atts(
            ctx,
            &a[0],
            &shortcodes::shortcode_parse_atts(&str_(1)),
            &str_(2),
        ),
        "get_shortcode_tags_in_content" => {
            json!(shortcodes::get_shortcode_tags_in_content(ctx, &str_(0)))
        }
        "apply_shortcodes" => json!(shortcodes::apply_shortcodes(ctx, &str_(0), b(&a[1]))),
        "wp_html_split" => json!(autop::wp_html_split(&str_(0))),
        "wp_replace_in_html_tags" => {
            let pairs: Vec<(String, String)> = a[1]
                .as_object()
                .map(|m| m.iter().map(|(k, v)| (k.clone(), s(v))).collect())
                .unwrap_or_default();
            let pairs: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            json!(autop::wp_replace_in_html_tags(&str_(0), &pairs))
        }
        "get_html_split_regex" => json!(autop::get_html_split_regex()),
        "get_shortcode_atts_regex" => json!(shortcodes::get_shortcode_atts_regex()),
        "wptexturize_primes" => json!(texturize::wptexturize_primes(
            ctx,
            &str_(0),
            &str_(1),
            &str_(2),
            &str_(3),
            &str_(4)
        )),
        "format_for_editor" => json!(escape::format_for_editor(ctx, &str_(0), None)),
        "wp_kses_decode_entities" => json!(kses::wp_kses_decode_entities(&str_(0))),
        "wp_kses_no_null" => json!(kses::wp_kses_no_null(&str_(0), true)),
        "wp_kses_stripslashes" => json!(kses::wp_kses_stripslashes(&str_(0))),
        "wp_kses_array_lc" => kses::wp_kses_array_lc(&a[0]),
        "wp_kses_html_error" => json!(kses::wp_kses_html_error(&str_(0))),
        "wp_allowed_protocols" => json!(escape::wp_allowed_protocols(ctx)),
        "wp_kses_uri_attributes" => json!(kses::wp_kses_uri_attributes(ctx)),
        "wp_spaces_regexp" => json!(texturize::wp_spaces_regexp(ctx)),
        "wp_get_word_count_type" => json!(text::wp_get_word_count_type(ctx)),
        "seems_utf8" => json!(sanitize::seems_utf8(str_(0).as_bytes())),
        _ => return None,
    };
    Some(r)
}

/// PHP json_encode turns sequential arrays into lists; normalize objects with keys
/// "0".."n-1" so both sides compare equal.
fn normalize(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let seq = m.keys().enumerate().all(|(i, k)| *k == i.to_string());
            if seq {
                Value::Array(m.values().map(normalize).collect())
            } else {
                Value::Object(m.iter().map(|(k, v)| (k.clone(), normalize(v))).collect())
            }
        }
        Value::Array(a) => Value::Array(a.iter().map(normalize).collect()),
        Value::Number(n) => json!(n.to_string()),
        other => other.clone(),
    }
}

/// Runs every case; returns `(ran, failures, unknown functions)`.
fn check(cases: &[Value]) -> (usize, Vec<String>, std::collections::BTreeSet<String>) {
    check_app(reference_like_app(), cases)
}

/// Runs every case on `app`; returns `(ran, failures, unknown functions)`.
fn check_app(
    app: Arc<App>,
    cases: &[Value],
) -> (usize, Vec<String>, std::collections::BTreeSet<String>) {
    let mut failures = Vec::new();
    let mut unknown = std::collections::BTreeSet::new();
    let mut ran = 0;
    for case in cases {
        let f = case[0].as_str().unwrap_or_default();
        let args = case[1].as_array().cloned().unwrap_or_default();
        let ctx = Ctx::cli(app.clone());
        let Some(got) = run(&ctx, f, &args) else {
            unknown.insert(f.to_string());
            continue;
        };
        ran += 1;
        let expected = &case[2];
        let ok = match expected {
            Value::String(e) => got.as_str() == Some(e.as_str()),
            Value::Object(m) if m.contains_key("json") => normalize(&got) == normalize(&m["json"]),
            _ => false,
        };
        if !ok {
            failures.push(format!(
                "{f}({}):\n  expected: {}\n       got: {}",
                Value::Array(args.clone()),
                expected,
                got
            ));
        }
    }
    (ran, failures, unknown)
}

#[test]
fn oracle_fixtures() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/oracle.json")).expect("fixture json");
    let (ran, failures, unknown) = check(&cases);
    assert!(unknown.is_empty(), "unknown oracle functions: {unknown:?}");
    assert!(ran > 1000);
    if !failures.is_empty() {
        panic!(
            "{} of {ran} oracle cases failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

/// Randomly generated inputs (token soup for wpautop/wptexturize/kses/make_clickable/
/// shortcodes/..., character soup for URLs, e-mails, CSS, attributes). Captured with
/// the full default `pre_kses` chain (`wp_pre_kses_less_than`, `wp_pre_kses_block_attributes`).
#[test]
fn oracle_random_fixtures() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/oracle_random.json")).expect("fixture json");
    let (ran, failures, unknown) = check(&cases);
    assert!(unknown.is_empty(), "unknown oracle functions: {unknown:?}");
    assert_eq!(ran, cases.len());
    if !failures.is_empty() {
        panic!(
            "{} of {ran} random oracle cases failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

/// Second random batch (review pass): kses in every context with entity/protocol
/// obfuscation, texturize, shortcodes, slugs, file names, attribute parsing through the
/// tag-processor rules (`wp_kses_hair`, duplicate `class` attributes in
/// `_wp_kses_sanitize_note_mention_classes`), `get_url_in_content` and the tag scanner
/// (script data states, `--!>` comment closers, rawtext elements), `wp_sprintf`,
/// `remove_accents` over all accent tables and locales.
#[test]
fn oracle_review_fixtures() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/oracle_review.json")).expect("fixture json");
    let (ran, failures, unknown) = check(&cases);
    assert!(unknown.is_empty(), "unknown oracle functions: {unknown:?}");
    assert_eq!(ran, cases.len());
    if !failures.is_empty() {
        panic!(
            "{} of {ran} review oracle cases failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

/// The kses cases again with no `wp_kses_allowed_html` callback registered (the default
/// `_wp_kses_allow_note_mention_span` filter only changes the `pre_comment_content`
/// context), which exercises the cached static allowed-HTML tables.
#[test]
fn oracle_kses_without_allowed_html_filter() {
    let mut cases: Vec<Value> = Vec::new();
    for data in [
        include_str!("fixtures/oracle_random.json"),
        include_str!("fixtures/oracle_review.json"),
        include_str!("fixtures/oracle_blocks.json"),
    ] {
        let all: Vec<Value> = serde_json::from_str(data).expect("fixture json");
        cases.extend(all.into_iter().filter(|c| {
            matches!(
                c[0].as_str(),
                Some(
                    "wp_kses"
                        | "wp_kses_post"
                        | "wp_kses_data"
                        | "wp_filter_nohtml_kses"
                        | "wp_kses_attr"
                        | "wp_kses_one_attr"
                )
            )
        }));
    }
    assert!(cases.len() > 500);
    let src = "define('WP_HOME','http://127.0.0.1:8082');define('WP_SITEURL','http://127.0.0.1:8082');$table_prefix = 'wp_';";
    let cfg = Config::parse_wp_config(src, rf_core::testing::web_root());
    let mut b = AppBuilder::new(cfg, None);
    rf_formatting::register(&mut b);
    assert!(b.hooks.remove_filter(
        "wp_kses_allowed_html",
        "_wp_kses_allow_note_mention_span",
        None
    ));
    assert!(b.hooks.has_filter("wp_kses_allowed_html", None).is_none());
    let (ran, failures, _) = check_app(b.build(), &cases);
    assert_eq!(ran, cases.len());
    if !failures.is_empty() {
        panic!(
            "{} of {ran} unfiltered kses cases failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

/// Block markup through kses (`wp_pre_kses_block_attributes` on `pre_kses`): block attribute
/// JSON re-encoding, attribute keys/values filtered, `core/template-part` `tagName`,
/// `<!-- ... --->` comment repair, unclosed/stray delimiters. Captured with the full default
/// `pre_kses` chain.
#[test]
fn oracle_block_kses_fixtures() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/oracle_blocks.json")).expect("fixture json");
    let (ran, failures, unknown) = check(&cases);
    assert!(unknown.is_empty(), "unknown oracle functions: {unknown:?}");
    assert_eq!(ran, cases.len());
    if !failures.is_empty() {
        panic!(
            "{} of {ran} block kses oracle cases failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

/// A `wp_spaces_regexp` filter (installed before WordPress loaded, so `wp_spaces_regexp()`'s
/// static cache holds it) returning `[\r\n\t ]|\xC2\xA0|&nbsp;|_|&#160;`:
/// wptexturize, convert_smilies and shortcode_unautop must honour the custom alternation.
#[test]
fn oracle_custom_spaces_regexp() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/oracle_spaces.json")).expect("fixture json");
    let src = "define('WP_HOME','http://127.0.0.1:8082');define('WP_SITEURL','http://127.0.0.1:8082');$table_prefix = 'wp_';";
    let cfg = Config::parse_wp_config(src, rf_core::testing::web_root());
    let mut b = AppBuilder::new(cfg, None);
    rf_formatting::register(&mut b);
    for t in [
        "wp_caption",
        "caption",
        "gallery",
        "playlist",
        "audio",
        "video",
        "embed",
        "t",
        "t-x",
        "t_x",
        "u",
    ] {
        register_shortcode(&mut b, t, test_shortcode);
    }
    b.hooks
        .add_filter("pre_option_use_smilies", "rf_test", 10, |_, _, _| {
            json!("1")
        });
    b.hooks
        .add_filter("wp_spaces_regexp", "rf_test", 10, |_, _, _| {
            json!(r"[\r\n\t ]|\xC2\xA0|&nbsp;|_|&#160;")
        });
    let (ran, failures, unknown) = check_app(b.build(), &cases);
    assert!(unknown.is_empty(), "unknown oracle functions: {unknown:?}");
    assert_eq!(ran, cases.len());
    if !failures.is_empty() {
        panic!(
            "{} of {ran} custom-spaces cases failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

/// Differential run against an external fixture file (`RF_ORACLE_FILE=...`), used during
/// development with randomly generated inputs. Ignored by default.
#[test]
#[ignore]
fn oracle_external() {
    let Ok(path) = std::env::var("RF_ORACLE_FILE") else {
        return;
    };
    let data = std::fs::read_to_string(path).expect("read fixture");
    let cases: Vec<Value> = serde_json::from_str(&data).expect("fixture json");
    let (ran, failures, _) = check(&cases);
    if !failures.is_empty() {
        std::fs::write(
            "/tmp/claude-1000/rf_oracle_failures.txt",
            failures.join("\n"),
        )
        .ok();
        panic!(
            "{} of {ran} cases failed (see /tmp/claude-1000/rf_oracle_failures.txt)",
            failures.len()
        );
    }
}
