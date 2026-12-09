//! # rf-formatting
//!
//! A port of WordPress 7.1.5's `wp-includes/formatting.php` (server-relevant parts),
//! `wp-includes/kses.php` and `wp-includes/shortcodes.php`.
//!
//! Functions that run filters (or read options) take `&Ctx`; pure functions do not.
//! WordPress names are kept (`snake_case`); PHP regexes are emulated with byte-level
//! `regex::bytes` patterns or hand-written scanners where PCRE features (lookbehind,
//! backreferences, possessive quantifiers, conditionals) are required.
//!
//! ## Public API (by module)
//!
//! * [`escape`] — `esc_html`, `esc_attr`, `esc_textarea`, `esc_js`, `esc_xml`,
//!   `tag_escape`, `esc_url` / `esc_url_ex` / `esc_url_protocols` / `esc_url_raw` /
//!   `sanitize_url`, `wp_allowed_protocols`, `_wp_specialchars` ([`escape::QuoteStyle`]),
//!   `wp_specialchars_decode`, `wp_check_invalid_utf8(_bytes)`, `htmlentities2`,
//!   `_deep_replace`, `format_for_editor`, `format_to_edit`, `wp_slash` / `wp_unslash`
//!   (identities: RustFolio never slashes request data).
//! * [`sanitize`] — `remove_accents` (+ `_with_locale`, `_bytes`), `seems_utf8`,
//!   `sanitize_title`, `sanitize_title_for_query`, `sanitize_title_with_dashes`,
//!   `sanitize_user`, `sanitize_key(_value)`, `sanitize_file_name`, `wp_get_mime_types`,
//!   `get_allowed_mime_types`, `wp_check_filetype`, `sanitize_sql_orderby`,
//!   `sanitize_html_class`, `sanitize_locale_name`, `is_email`, `sanitize_email`,
//!   `sanitize_text_field`, `sanitize_textarea_field`, `_sanitize_text_fields(_value)`,
//!   `sanitize_mime_type`, `sanitize_trackback_urls`, `sanitize_hex_color(_no_hash)`,
//!   `maybe_hash_hex_color`, `sanitize_option`, `add_settings_error`
//!   ([`sanitize::SettingsErrors`]), `get_available_languages`, `is_timezone_identifier`.
//! * [`autop`] — `wpautop`, `shortcode_unautop(_with)`, `wp_html_split`,
//!   `get_html_split_regex`, `wp_replace_in_html_tags`, `_autop_newline_preservation_helper`.
//! * [`texturize`] — `wptexturize`, `wptexturize_primes`, `_wptexturize_pushpop_element`,
//!   `convert_chars`, `convert_invalid_entities`, `capital_P_dangit`, `wp_spaces_regexp`,
//!   [`texturize::WpCockneyReplace`].
//! * [`smilies`] — `smilies_init`, `translate_smiley`, `convert_smilies`
//!   ([`smilies::WpSmiliesTrans`] presets `$wpsmiliestrans`).
//! * [`emoji`] — `wp_encode_emoji`, `wp_staticize_emoji`, `wp_staticize_emoji_for_email`,
//!   `_wp_emoji_list`.
//! * [`text`] — `make_clickable`, `_make_clickable_rel_attr`, `_split_str_by_whitespace`,
//!   `wp_rel_callback`, `wp_rel_nofollow`, `wp_rel_ugc`, `wp_targeted_link_rel(_callback)`,
//!   `force_balance_tags`, `balanceTags`, `wp_strip_all_tags`, `normalize_whitespace`,
//!   `wp_trim_words`, `wp_get_word_count_type`, `wp_trim_excerpt`, `wp_html_excerpt`,
//!   `wp_sprintf`, `wp_sprintf_l`, `antispambot`, `zeroise`, `backslashit`,
//!   `trailingslashit`, `untrailingslashit`, `map_deep`, `stripslashes_deep`,
//!   `stripslashes_from_strings_only`, `urlencode_deep`, `rawurlencode_deep`,
//!   `urldecode_deep`, `wp_parse_str`, `wp_iso_descrambler`, `human_time_diff`.
//! * [`url`] — `wp_parse_url(_component)`, `parse_url`, `wp_make_link_relative`,
//!   `url_shorten`, `utf8_uri_encode`, `wp_basename`, `links_add_base_url`,
//!   `links_add_target`, `get_url_in_content`, `wp_internal_hosts`, `wp_is_internal_link`,
//!   `make_absolute_url`.
//! * [`kses`] — `wp_kses` ([`kses::AllowedHtml`]), `wp_kses_hook`, `wp_kses_split(2)`,
//!   `wp_kses_attr`, `wp_kses_attr_check`, `wp_kses_hair`, `wp_kses_hair_parse`,
//!   `wp_kses_attr_parse`, `wp_kses_one_attr`, `wp_kses_check_attr_val`,
//!   `wp_kses_bad_protocol(_once, _once2)`, `wp_kses_no_null`, `wp_kses_stripslashes`,
//!   `wp_kses_array_lc`, `wp_kses_html_error`, `wp_kses_normalize_entities(2, 3)`,
//!   `wp_kses_named_entities`, `wp_kses_xml_named_entities`, `valid_unicode`,
//!   `wp_kses_decode_entities`, `wp_kses_allowed_html`, `wp_kses_uri_attributes`,
//!   `wp_kses_data`, `wp_filter_kses`, `wp_kses_post(_deep)`, `wp_filter_post_kses`,
//!   `wp_filter_nohtml_kses`, `kses_init(_filters)`, `kses_remove_filters`,
//!   `safecss_filter_attr`, `SAFE_STYLE_CSS`, `_wp_add_global_attributes`,
//!   `_wp_kses_allow_pdf_objects`, `wp_pre_kses_less_than`,
//!   `_wp_kses_allow_note_mention_span`, `_wp_kses_sanitize_note_mention_classes`,
//!   `allowedposttags`, `allowedtags`, `allowedentitynames`.
//! * [`shortcodes`] — `add_shortcode`, `remove_shortcode`, `remove_all_shortcodes`,
//!   `shortcode_exists`, `has_shortcode`, `get_shortcode_tags_in_content`,
//!   `do_shortcode`, `apply_shortcodes`, `do_shortcode_tag`, `do_shortcodes_in_html_tags`,
//!   `unescape_invalid_shortcodes`, `get_shortcode_regex`, `get_shortcode_atts_regex`,
//!   `shortcode_parse_atts`, `shortcode_atts(_str)`, `strip_shortcodes`,
//!   `strip_shortcode_tag`; boot-time [`shortcodes::ShortcodeRegistry`] /
//!   `register_shortcode`; callbacks are [`shortcodes::ShortcodeCallback`]; the
//!   `$shortcode_tags` table itself: `get_shortcode_tags`, `set_shortcode_tags`,
//!   `replace_shortcode_tags`, `get_shortcode_callback`.
//! * [`entities`] — HTML5 character-reference decoding (`WP_HTML_Decoder` port),
//!   PHP's `html_entity_decode` / `html_entity_decode_ex` ([`entities::EntDocType`]) and
//!   `ent2ncr`.
//! * [`https`] — https-migration.php: `wp_replace_insecure_home_url`,
//!   `wp_should_replace_insecure_home_url`, `wp_update_urls_to_https`,
//!   `wp_update_https_migration_required`, and `wp_is_using_https` (+ home/site variants).
//! * [`util`] — `get_locale`, `is_admin`, `current_user_can` through the pluggable
//!   [`util::CapabilityChecker`] (`set_capability_checker`), gettext filter helpers.
//! * [`blockkses`] — `wp_pre_kses_block_attributes` (installed on `pre_kses`),
//!   `filter_block_content`, `filter_block_kses`, `filter_block_kses_value`, with a private
//!   `WP_Block_Parser` / `serialize_block` port and PHP-exact `json_decode`/`json_encode`
//!   of block attributes ([`blockkses::PhpVal`]).
//! * [`spaces`] — the `wp_spaces_regexp()` alternation ([`spaces::Spaces`]) honoured by
//!   `wptexturize`, `wptexturize_primes`, `shortcode_unautop` and `convert_smilies`.
//! * [`phpfn`], [`preg`], [`tagscan`] — PHP builtin / PCRE / HTML tag-scanning helpers
//!   (incl. `strip_tags`, `strip_tags_allowed( $s, "<a><b>" )`, `strip_tags_allowed_list`).
//!
//! [`register`] installs the shortcode registry and the `default-filters.php` hooks whose
//! callbacks live in this crate (hook ids are the PHP function names).

pub mod autop;
pub mod blockkses;
pub mod data;
pub mod emoji;
pub mod entities;
pub mod escape;
pub mod https;
pub mod kses;
pub mod libxml;
pub mod notices;
pub mod phpfn;
pub mod preg;
pub mod sanitize;
pub mod shortcodes;
pub mod smilies;
pub mod spaces;
pub mod tagscan;
pub mod text;
pub mod texturize;
pub mod url;
pub mod util;

pub use autop::{shortcode_unautop, wpautop};
pub use entities::{html_entity_decode, html_entity_decode_ex};
pub use phpfn::{strip_tags_allowed, strip_tags_allowed_list};
pub use escape::{
    esc_attr, esc_html, esc_js, esc_textarea, esc_url, esc_url_raw, esc_xml, sanitize_url,
};
pub use kses::{wp_kses, wp_kses_data, wp_kses_post};
pub use sanitize::{
    sanitize_email, sanitize_key, sanitize_text_field, sanitize_textarea_field, sanitize_title,
    sanitize_user,
};
pub use shortcodes::{add_shortcode, do_shortcode, shortcode_atts, strip_shortcodes};
pub use texturize::wptexturize;

use rf_core::{AppBuilder, Ctx, Value};
use util::vstr;

type StrFilter = fn(&Ctx, &str) -> String;

/// `add_filter( $tag, $fn, $priority )` for a string → string callback.
fn sf(b: &mut AppBuilder, tag: &str, id: &str, priority: i32, cb: StrFilter) {
    b.hooks.add_filter(tag, id, priority, move |ctx, v, _| {
        Value::String(cb(ctx, &vstr(&v)))
    });
}

/// A `default-filters.php` filter that is only added inside `if ( is_admin() )`.
fn sf_admin(b: &mut AppBuilder, tag: &str, id: &str, priority: i32, cb: StrFilter) {
    b.hooks.add_filter(tag, id, priority, move |ctx, v, _| {
        if util::is_admin(ctx) {
            Value::String(cb(ctx, &vstr(&v)))
        } else {
            v
        }
    });
}

fn specialchars(_: &Ctx, s: &str) -> String {
    escape::_wp_specialchars(s, escape::QuoteStyle::NoQuotes, false)
}
fn trim(_: &Ctx, s: &str) -> String {
    phpfn::trim(s).to_string()
}
fn strip_tags(_: &Ctx, s: &str) -> String {
    phpfn::strip_tags(s)
}
fn strip_all_tags(_: &Ctx, s: &str) -> String {
    text::wp_strip_all_tags(s, false)
}
fn sanitize_url_cb(ctx: &Ctx, s: &str) -> String {
    escape::sanitize_url(ctx, s, None)
}
fn sanitize_title_cb(ctx: &Ctx, s: &str) -> String {
    sanitize::sanitize_title(ctx, s, "", "save")
}
fn balance_tags_cb(ctx: &Ctx, s: &str) -> String {
    text::balanceTags(ctx, s, false)
}
fn force_balance(_: &Ctx, s: &str) -> String {
    text::force_balance_tags(s)
}
fn convert_chars(_: &Ctx, s: &str) -> String {
    texturize::convert_chars(s)
}
fn convert_invalid(_: &Ctx, s: &str) -> String {
    texturize::convert_invalid_entities(s)
}
fn autop(_: &Ctx, s: &str) -> String {
    autop::wpautop(s, true)
}
fn shortcodes_cb(ctx: &Ctx, s: &str) -> String {
    shortcodes::do_shortcode(ctx, s, false)
}
fn antispambot(_: &Ctx, s: &str) -> String {
    text::antispambot(s, 0)
}
fn urldecode(_: &Ctx, s: &str) -> String {
    rf_core::util::urldecode(s)
}

/// Install this crate's registries and the `default-filters.php` hooks implemented here.
///
/// Not installed (owned elsewhere): `wp_filter_content_tags`, `do_blocks`,
/// `wp_filter_global_styles_post`, the
/// `get_the_excerpt` => `wp_trim_excerpt` hook (needs the post; use
/// [`text::wp_trim_excerpt`]). Hooks that WordPress adds only `if ( is_admin() )` are
/// installed unconditionally but act only on admin requests.
pub fn register(b: &mut AppBuilder) {
    b.registry::<shortcodes::ShortcodeRegistry>();

    // Strip, trim, kses, special chars for string saves.
    for tag in [
        "pre_term_name",
        "pre_comment_author_name",
        "pre_link_name",
        "pre_link_target",
        "pre_link_rel",
        "pre_user_display_name",
        "pre_user_first_name",
        "pre_user_last_name",
        "pre_user_nickname",
    ] {
        sf(
            b,
            tag,
            "sanitize_text_field",
            10,
            sanitize::sanitize_text_field,
        );
        sf(b, tag, "wp_filter_kses", 10, kses::wp_filter_kses);
        sf(b, tag, "_wp_specialchars", 30, specialchars);
    }
    // Strip, kses, special chars for string display.
    for tag in [
        "term_name",
        "comment_author_name",
        "link_name",
        "link_target",
        "link_rel",
        "user_display_name",
        "user_first_name",
        "user_last_name",
        "user_nickname",
    ] {
        sf_admin(
            b,
            tag,
            "sanitize_text_field",
            10,
            sanitize::sanitize_text_field,
        );
        sf_admin(b, tag, "wp_kses_data", 10, kses::wp_kses_data);
        sf(b, tag, "_wp_specialchars", 30, specialchars);
    }
    // Kses only for textarea saves.
    for tag in [
        "pre_term_description",
        "pre_link_description",
        "pre_link_notes",
        "pre_user_description",
    ] {
        sf(b, tag, "wp_filter_kses", 10, kses::wp_filter_kses);
    }
    // Kses only for textarea admin displays.
    for tag in [
        "term_description",
        "link_description",
        "link_notes",
        "user_description",
    ] {
        sf_admin(b, tag, "wp_kses_data", 10, kses::wp_kses_data);
    }
    sf_admin(b, "comment_text", "wp_kses_post", 10, kses::wp_kses_post);
    // Email saves.
    for tag in ["pre_comment_author_email", "pre_user_email"] {
        sf(b, tag, "trim", 10, trim);
        sf(b, tag, "sanitize_email", 10, sanitize::sanitize_email);
        sf(b, tag, "wp_filter_kses", 10, kses::wp_filter_kses);
    }
    // Email admin display.
    for tag in ["comment_author_email", "user_email"] {
        sf(b, tag, "sanitize_email", 10, sanitize::sanitize_email);
        sf_admin(b, tag, "wp_kses_data", 10, kses::wp_kses_data);
    }
    // Save URL.
    for tag in [
        "pre_comment_author_url",
        "pre_user_url",
        "pre_link_url",
        "pre_link_image",
        "pre_link_rss",
        "pre_post_guid",
    ] {
        sf(b, tag, "wp_strip_all_tags", 10, strip_all_tags);
        sf(b, tag, "sanitize_url", 10, sanitize_url_cb);
        sf(b, tag, "wp_filter_kses", 10, kses::wp_filter_kses);
    }
    // Display URL.
    for tag in [
        "user_url",
        "link_url",
        "link_image",
        "link_rss",
        "comment_url",
        "post_guid",
    ] {
        sf_admin(b, tag, "wp_strip_all_tags", 10, strip_all_tags);
        sf(b, tag, "esc_url", 10, escape::esc_url);
        sf_admin(b, tag, "wp_kses_data", 10, kses::wp_kses_data);
    }
    // Slugs.
    sf(b, "pre_term_slug", "sanitize_title", 10, sanitize_title_cb);
    // Keys.
    for tag in [
        "pre_post_type",
        "pre_post_status",
        "pre_post_comment_status",
        "pre_post_ping_status",
    ] {
        sf(b, tag, "sanitize_key", 10, sanitize::sanitize_key);
    }
    // Mime types.
    sf(
        b,
        "pre_post_mime_type",
        "sanitize_mime_type",
        10,
        sanitize::sanitize_mime_type,
    );
    sf(
        b,
        "post_mime_type",
        "sanitize_mime_type",
        10,
        sanitize::sanitize_mime_type,
    );
    // Places to balance tags on input.
    for tag in [
        "content_save_pre",
        "excerpt_save_pre",
        "comment_save_pre",
        "pre_comment_content",
    ] {
        sf(b, tag, "convert_invalid_entities", 10, convert_invalid);
        sf(b, tag, "balanceTags", 50, balance_tags_cb);
    }
    // Format strings for display.
    for tag in [
        "comment_author",
        "term_name",
        "link_name",
        "link_description",
        "link_notes",
        "bloginfo",
        "wp_title",
        "document_title",
        "widget_title",
    ] {
        sf(b, tag, "wptexturize", 10, texturize::wptexturize);
        sf(b, tag, "convert_chars", 10, convert_chars);
        sf(b, tag, "esc_html", 10, escape::esc_html);
    }
    // Format WordPress.
    for tag in ["the_content", "the_title", "wp_title", "document_title"] {
        sf(b, tag, "capital_P_dangit", 11, texturize::capital_P_dangit);
    }
    sf(
        b,
        "comment_text",
        "capital_P_dangit",
        31,
        texturize::capital_P_dangit,
    );
    // Format titles.
    for tag in [
        "single_post_title",
        "single_cat_title",
        "single_tag_title",
        "single_month_title",
        "nav_menu_attr_title",
        "nav_menu_description",
    ] {
        sf(b, tag, "wptexturize", 10, texturize::wptexturize);
        sf(b, tag, "strip_tags", 10, strip_tags);
    }
    // Format text area for display.
    for tag in ["term_description", "get_the_post_type_description"] {
        sf(b, tag, "wptexturize", 10, texturize::wptexturize);
        sf(b, tag, "convert_chars", 10, convert_chars);
        sf(b, tag, "wpautop", 10, autop);
        sf(b, tag, "shortcode_unautop", 10, autop::shortcode_unautop);
    }
    // Format for RSS.
    sf(b, "term_name_rss", "convert_chars", 10, convert_chars);
    // Display filters.
    sf(b, "the_title", "wptexturize", 10, texturize::wptexturize);
    sf(b, "the_title", "convert_chars", 10, convert_chars);
    sf(b, "the_title", "trim", 10, trim);

    sf(b, "the_content", "wptexturize", 10, texturize::wptexturize);
    sf(
        b,
        "the_content",
        "convert_smilies",
        20,
        smilies::convert_smilies,
    );
    sf(b, "the_content", "wpautop", 10, autop);
    sf(
        b,
        "the_content",
        "shortcode_unautop",
        10,
        autop::shortcode_unautop,
    );
    sf(b, "the_content", "do_shortcode", 11, shortcodes_cb);

    sf(b, "the_excerpt", "wptexturize", 10, texturize::wptexturize);
    sf(
        b,
        "the_excerpt",
        "convert_smilies",
        10,
        smilies::convert_smilies,
    );
    sf(b, "the_excerpt", "convert_chars", 10, convert_chars);
    sf(b, "the_excerpt", "wpautop", 10, autop);
    sf(
        b,
        "the_excerpt",
        "shortcode_unautop",
        10,
        autop::shortcode_unautop,
    );

    sf(
        b,
        "the_post_thumbnail_caption",
        "wptexturize",
        10,
        texturize::wptexturize,
    );
    sf(
        b,
        "the_post_thumbnail_caption",
        "convert_smilies",
        10,
        smilies::convert_smilies,
    );
    sf(
        b,
        "the_post_thumbnail_caption",
        "convert_chars",
        10,
        convert_chars,
    );

    sf(b, "comment_text", "wptexturize", 10, texturize::wptexturize);
    sf(b, "comment_text", "convert_chars", 10, convert_chars);
    sf(b, "comment_text", "make_clickable", 9, text::make_clickable);
    sf(b, "comment_text", "force_balance_tags", 25, force_balance);
    sf(
        b,
        "comment_text",
        "convert_smilies",
        20,
        smilies::convert_smilies,
    );
    sf(b, "comment_text", "wpautop", 30, autop);

    sf(b, "comment_excerpt", "convert_chars", 10, convert_chars);
    sf(b, "list_cats", "wptexturize", 10, texturize::wptexturize);

    b.hooks
        .add_filter("wp_sprintf", "wp_sprintf_l", 10, |ctx, v, args| {
            Value::String(text::wp_sprintf_l(
                ctx,
                &vstr(&v),
                args.first().unwrap_or(&Value::Null),
            ))
        });

    sf(b, "widget_text", "balanceTags", 10, balance_tags_cb);
    sf(
        b,
        "widget_text_content",
        "capital_P_dangit",
        11,
        texturize::capital_P_dangit,
    );
    sf(
        b,
        "widget_text_content",
        "wptexturize",
        10,
        texturize::wptexturize,
    );
    sf(
        b,
        "widget_text_content",
        "convert_smilies",
        20,
        smilies::convert_smilies,
    );
    sf(b, "widget_text_content", "wpautop", 10, autop);
    sf(
        b,
        "widget_text_content",
        "shortcode_unautop",
        10,
        autop::shortcode_unautop,
    );
    sf(b, "widget_text_content", "do_shortcode", 11, shortcodes_cb);
    // HTTPS migration (https-migration.php).
    for tag in ["the_content", "the_excerpt", "widget_text_content"] {
        sf(
            b,
            tag,
            "wp_replace_insecure_home_url",
            10,
            https::wp_replace_insecure_home_url,
        );
    }
    b.hooks.add_action(
        "update_option_home",
        "wp_update_https_migration_required",
        10,
        |ctx, args| {
            let null = Value::Null;
            if let Err(e) = https::wp_update_https_migration_required(
                ctx,
                args.first().unwrap_or(&null),
                args.get(1).unwrap_or(&null),
            ) {
                tracing::warn!("wp_update_https_migration_required: {e}");
            }
        },
    );
    sf(b, "widget_block_content", "do_shortcode", 11, shortcodes_cb);

    // RSS filters.
    sf(b, "the_title_rss", "strip_tags", 10, strip_tags);
    sf(b, "the_title_rss", "ent2ncr", 8, entities::ent2ncr);
    sf(b, "the_title_rss", "esc_html", 10, escape::esc_html);
    sf(b, "the_content_rss", "ent2ncr", 8, entities::ent2ncr);
    sf(
        b,
        "the_content_feed",
        "wp_staticize_emoji",
        10,
        emoji::wp_staticize_emoji,
    );
    sf(b, "the_excerpt_rss", "convert_chars", 10, convert_chars);
    sf(b, "the_excerpt_rss", "ent2ncr", 8, entities::ent2ncr);
    sf(b, "comment_author_rss", "ent2ncr", 8, entities::ent2ncr);
    sf(b, "comment_text_rss", "ent2ncr", 8, entities::ent2ncr);
    sf(b, "comment_text_rss", "esc_html", 10, escape::esc_html);
    sf(
        b,
        "comment_text_rss",
        "wp_staticize_emoji",
        10,
        emoji::wp_staticize_emoji,
    );
    sf(b, "bloginfo_rss", "ent2ncr", 8, entities::ent2ncr);
    sf(b, "the_author", "ent2ncr", 8, entities::ent2ncr);
    sf(b, "the_guid", "esc_url", 10, escape::esc_url);

    // Email filters.
    b.hooks.add_filter(
        "wp_mail",
        "wp_staticize_emoji_for_email",
        10,
        |ctx, v, _| emoji::wp_staticize_emoji_for_email(ctx, v),
    );

    // Misc filters.
    sf(
        b,
        "option_blog_charset",
        "_wp_specialchars",
        10,
        specialchars,
    );
    sf(
        b,
        "pre_kses",
        "wp_pre_kses_less_than",
        10,
        kses::wp_pre_kses_less_than,
    );
    b.hooks.add_filter_arc(
        "pre_kses",
        blockkses::PRE_KSES_BLOCK_ATTRIBUTES_ID,
        10,
        blockkses::pre_kses_block_attributes_filter(),
    );
    b.hooks.add_filter(
        "sanitize_title",
        "sanitize_title_with_dashes",
        10,
        |_ctx, v, args| {
            let raw = args.first().map(vstr).unwrap_or_default();
            let context = args
                .get(1)
                .map(vstr)
                .unwrap_or_else(|| "display".to_string());
            Value::String(sanitize::sanitize_title_with_dashes(
                &vstr(&v),
                &raw,
                &context,
            ))
        },
    );
    sf(b, "pre_comment_content", "wp_rel_ugc", 15, text::wp_rel_ugc);
    b.hooks.add_filter(
        "wp_kses_allowed_html",
        "_wp_kses_allow_note_mention_span",
        10,
        |_ctx, v, args| {
            kses::_wp_kses_allow_note_mention_span(v, &args.first().map(vstr).unwrap_or_default())
        },
    );
    sf(
        b,
        "pre_comment_content",
        "_wp_kses_sanitize_note_mention_classes",
        11,
        kses::_wp_kses_sanitize_note_mention_classes,
    );
    sf(b, "comment_email", "antispambot", 10, antispambot);
    sf(b, "editable_slug", "urldecode", 10, urldecode);
    sf(b, "editable_slug", "esc_textarea", 10, escape::esc_textarea);
    sf(b, "title_save_pre", "trim", 10, trim);

    // Actions.
    b.hooks.add_action("init", "smilies_init", 5, |ctx, _| {
        smilies::smilies_init(ctx)
    });
    b.hooks
        .add_action("init", "kses_init", 10, |ctx, _| kses::kses_init(ctx));
    b.hooks
        .add_action("set_current_user", "kses_init", 10, |ctx, _| {
            kses::kses_init(ctx)
        });

    // the_excerpt_embed.
    sf(
        b,
        "the_excerpt_embed",
        "wptexturize",
        10,
        texturize::wptexturize,
    );
    sf(b, "the_excerpt_embed", "convert_chars", 10, convert_chars);
    sf(b, "the_excerpt_embed", "wpautop", 10, autop);
    sf(
        b,
        "the_excerpt_embed",
        "shortcode_unautop",
        10,
        autop::shortcode_unautop,
    );
}
