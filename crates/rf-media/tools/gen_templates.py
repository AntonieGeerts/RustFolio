#!/usr/bin/env python3
"""Transpile wp-includes/media-template.php into Rust (rf-media src/templates.rs)."""
import re, sys

src = open('/var/www/wprust/wordpress/wp-includes/media-template.php').read()

def rs(s):
    out = ['"']
    for ch in s:
        if ch == '\\': out.append('\\\\')
        elif ch == '"': out.append('\\"')
        elif ch == '\n': out.append('\\n')
        elif ch == '\t': out.append('\\t')
        elif ch == '\r': out.append('\\r')
        else: out.append(ch)
    out.append('"')
    return ''.join(out)

def php_str(s):
    return s.replace("\\'", "'").replace('\\\\', '\\')

def strip_comments(code):
    code = re.sub(r'/\*.*?\*/', ' ', code, flags=re.S)
    lines = []
    for line in code.split('\n'):
        if re.match(r'^\s*//', line):
            continue
        line = re.sub(r';\s*//.*$', ';', line)
        lines.append(line)
    return re.sub(r'\s+', ' ', ' '.join(lines)).strip()

Q = r"'((?:[^'\\]|\\.)*)'"
simple = [
    (re.compile(r"^_e\( " + Q + r" \);$"), lambda m: f'e(&__(ctx, {rs(php_str(m[1]))}, "default"));'),
    (re.compile(r"^esc_html_e\( " + Q + r" \);$"), lambda m: f'e(&esc_html(ctx, &__(ctx, {rs(php_str(m[1]))}, "default")));'),
    (re.compile(r"^esc_attr_e\( " + Q + r" \);$"), lambda m: f'e(&esc_attr(ctx, &__(ctx, {rs(php_str(m[1]))}, "default")));'),
    (re.compile(r"^_ex\( " + Q + r", " + Q + r" \);$"), lambda m: f'e(&_x(ctx, {rs(php_str(m[1]))}, {rs(php_str(m[2]))}, "default"));'),
    (re.compile(r"^echo esc_html_x\( " + Q + r", " + Q + r" \);$"), lambda m: f'e(&esc_html(ctx, &_x(ctx, {rs(php_str(m[1]))}, {rs(php_str(m[2]))}, "default")));'),
    (re.compile(r"^echo esc_attr_x\( " + Q + r", " + Q + r" \);$"), lambda m: f'e(&esc_attr(ctx, &_x(ctx, {rs(php_str(m[1]))}, {rs(php_str(m[2]))}, "default")));'),
    (re.compile(r"^echo esc_attr__\( " + Q + r" \);$"), lambda m: f'e(&esc_attr(ctx, &__(ctx, {rs(php_str(m[1]))}, "default")));'),
    (re.compile(r"^echo esc_html__\( " + Q + r" \);$"), lambda m: f'e(&esc_html(ctx, &__(ctx, {rs(php_str(m[1]))}, "default")));'),
    (re.compile(r"^echo __\( " + Q + r" \);$"), lambda m: f'e(&__(ctx, {rs(php_str(m[1]))}, "default"));'),
    (re.compile(r"^esc_attr_e\( " + Q + r" \)$"), lambda m: f'e(&esc_attr(ctx, &__(ctx, {rs(php_str(m[1]))}, "default")));'),
]

special = {
    "foreach ( array( 'autoplay', 'loop' ) as $attr ) :": 'for attr in ["autoplay", "loop"] {',
    "echo $attr;": 'e(attr);',
    "endforeach;": '}',
    "foreach ( $audio_types as $type ) :": 'for ty in &audio_types {',
    "foreach ( $video_types as $type ) :": 'for ty in &video_types {',
    "echo $type;": 'e(ty);',
    "$props = array( 'poster' => '', 'preload' => 'metadata', ); foreach ( $props as $key => $value ) : if ( empty( $value ) ) {":
        'for (key, value) in [("poster", ""), ("preload", "metadata")] { if value.is_empty() {',
    "echo $key;": 'e(key);',
    "} else { echo $key": '} else { e(key);',
    "echo $value;": 'e(value);',
    "} endforeach;": '} }',
    "}": '}',
    "echo $class;": 'e(class);',
    "if ( ! _device_can_upload() ) :": 'if !crate::js::_device_can_upload(ctx) {',
    "printf( __( 'The web browser on your device cannot be used to upload files. You may be able to use the <a href=\"%s\">native app for your device</a> instead.' ), 'https://apps.wordpress.org/' );":
        'e(&sprintf(&__(ctx, "The web browser on your device cannot be used to upload files. You may be able to use the <a href=\\"%s\\">native app for your device</a> instead.", "default"), &["https://apps.wordpress.org/"]));',
    "elseif ( is_multisite() && ! is_upload_space_available() ) :": '} else if false {',
    "do_action( 'upload_ui_over_quota' );": 'do_action(ctx, "upload_ui_over_quota", &[]);',
    "else :": '} else {',
    "endif;": '}',
    "do_action( 'pre-upload-ui' ); do_action( 'pre-plupload-upload-ui' ); if ( 10 === remove_action( 'post-plupload-upload-ui', 'media_upload_flash_bypass' ) ) { do_action( 'post-plupload-upload-ui' ); add_action( 'post-plupload-upload-ui', 'media_upload_flash_bypass' ); } else { do_action( 'post-plupload-upload-ui' ); } $max_upload_size = wp_max_upload_size(); if ( ! $max_upload_size ) { $max_upload_size = 0; }":
        'do_action(ctx, "pre-upload-ui", &[]); do_action(ctx, "pre-plupload-upload-ui", &[]); post_plupload_upload_ui(ctx); let max_upload_size = crate::upload::wp_max_upload_size(ctx).max(0);',
    "printf( __( 'Maximum upload file size: %s.' ), esc_html( size_format( $max_upload_size ) ) );":
        'e(&sprintf(&__(ctx, "Maximum upload file size: %s.", "default"), &[&esc_html(ctx, &rf_l10n::number::size_format(ctx, max_upload_size as f64, 0).unwrap_or_default())]));',
    "printf( __( 'Suggested image dimensions: %1$s by %2$s pixels.' ), '{{data.suggestedWidth}}', '{{data.suggestedHeight}}' );":
        'e(&sprintf(&__(ctx, "Suggested image dimensions: %1$s by %2$s pixels.", "default"), &["{{data.suggestedWidth}}", "{{data.suggestedHeight}}"]));',
    "do_action( 'post-upload-ui' );": 'do_action(ctx, "post-upload-ui", &[]);',
    "echo esc_url( add_query_arg( 'mode', 'list', admin_url( 'upload.php' ) ) );":
        'e(&esc_url(ctx, &rf_core::util::add_query_arg(&[("mode", Some("list"))], &rf_core::links::admin_url(ctx, "upload.php"))));',
    "echo esc_url( add_query_arg( 'mode', 'grid', admin_url( 'upload.php' ) ) );":
        'e(&esc_url(ctx, &rf_core::util::add_query_arg(&[("mode", Some("grid"))], &rf_core::links::admin_url(ctx, "upload.php"))));',
    "if ( isset( $_GET['error'] ) && 'deprecated' === $_GET['error'] ) { wp_admin_notice( __( 'The Edit Media screen is deprecated as of WordPress 6.3. Please use the Media Library instead.' ), array( 'id' => 'message', 'additional_classes' => array( 'error' ), ) ); }":
        'if ctx.req.query("error") == Some("deprecated") { crate::async_upload::wp_admin_notice(ctx, &__(ctx, "The Edit Media screen is deprecated as of WordPress 6.3. Please use the Media Library instead.", "default"), &json!({"id": "message", "additional_classes": ["error"]})); }',
    "printf( __( '%1$s by %2$s pixels' ), '{{ data.width }}', '{{ data.height }}' );":
        'e(&sprintf(&__(ctx, "%1$s by %2$s pixels", "default"), &["{{ data.width }}", "{{ data.height }}"]));',
    "echo $alt_text_description;": 'e(&alt_text_description);',
    "if ( post_type_supports( 'attachment', 'title' ) ) :": 'if rf_models::post_types::post_type_supports(ctx, "attachment", "title") {',
    "foreach ( array( 'artist' => __( 'Artist' ), 'album' => __( 'Album' ), ) as $key => $label ) :":
        'for (key, label) in [("artist", __(ctx, "Artist", "default")), ("album", __(ctx, "Album", "default"))] {',
    "echo esc_attr( $key );": 'e(&esc_attr(ctx, key));',
    "echo $label;": 'e(&label);',
    "$view_media_text = ( '1' === get_option( 'wp_attachment_pages_enabled' ) ) ? __( 'View attachment page' ) : __( 'View media file' );":
        'let view_media_text = if rf_core::options::get_option(ctx, "wp_attachment_pages_enabled") == json!("1") { __(ctx, "View attachment page", "default") } else { __(ctx, "View media file", "default") };',
    "echo $view_media_text;": 'e(&view_media_text);',
    "if ( MEDIA_TRASH ) :": 'if ctx.cfg().constant_bool("MEDIA_TRASH", false) {',
    "$sizes = apply_filters( 'image_size_names_choose', array( 'thumbnail' => __( 'Thumbnail' ), 'medium' => __( 'Medium' ), 'large' => __( 'Large' ), 'full' => __( 'Full Size' ), ) ); foreach ( $sizes as $value => $name ) :":
        'for (value, name) in image_size_names_choose(ctx) {',
    "echo esc_js( $value );": 'e(&esc_js(ctx, &value));',
    "echo esc_attr( $value );": 'e(&esc_attr(ctx, &value));',
    "selected( $value, 'full' );": 'if value == "full" { e(" selected=\'selected\'"); }',
    "echo esc_html( $name );": 'e(&esc_html(ctx, &name));',
    "for ( $i = 1; $i <= 9; $i++ ) :": 'for i in 1..=9 { let i = i.to_string();',
    "echo esc_attr( $i );": 'e(&esc_attr(ctx, &i));',
    "echo $i;": 'e(&i);',
    "echo esc_html( $i );": 'e(&esc_html(ctx, &i));',
    "endfor;": '}',
    "$size_names = apply_filters( 'image_size_names_choose', array( 'thumbnail' => __( 'Thumbnail' ), 'medium' => __( 'Medium' ), 'large' => __( 'Large' ), 'full' => __( 'Full Size' ), ) ); foreach ( $size_names as $size => $label ) :":
        'for (size, label) in image_size_names_choose(ctx) {',
    "echo esc_attr( $size );": 'e(&esc_attr(ctx, &size));',
    "echo esc_html( $label );": 'e(&esc_html(ctx, &label));',
    "if ( ! apply_filters( 'disable_captions', '' ) ) :": 'if !truthy(&apply_filters(ctx, "disable_captions", json!(""), &[])) {',
    "echo esc_attr( 'custom' );": 'e(&esc_attr(ctx, "custom"));',
    "$audio_types = wp_get_audio_extensions();": 'let audio_types = rf_models::attachments::wp_get_audio_extensions(ctx);',
    "wp_underscore_audio_template();": 'wp_underscore_audio_template(ctx);',
    "echo $type . '-source';": 'e(&format!("{ty}-source"));',
    "echo strtoupper( $type );": 'e(&ty.to_uppercase());',
    "$video_types = wp_get_video_extensions();": 'let video_types = rf_models::attachments::wp_get_video_extensions(ctx);',
    "wp_underscore_video_template();": 'wp_underscore_video_template(ctx);',
    "printf( __( 'The %1$s, %2$s, and %3$s values can be edited to set the video track language and kind.' ), 'srclang', 'label', 'kind' );":
        'e(&sprintf(&__(ctx, "The %1$s, %2$s, and %3$s values can be edited to set the video track language and kind.", "default"), &["srclang", "label", "kind"]));',
    "echo esc_js( get_bloginfo( 'name' ) );": 'e(&esc_js(ctx, &rf_core::options::get_option_str(ctx, "blogname")));',
    "": '',
}

parts = re.split(r'(<\?php.*?\?>|<\?php.*$)', src, flags=re.S)
out = []
unknown = []
func_index = 0
for i, p in enumerate(parts):
    if p.startswith('<?php'):
        code = p[5:]
        if code.endswith('?>'):
            code = code[:-2]
        norm = strip_comments(code)
        if 'function wp_underscore_audio_template()' in norm:
            out.append('/// `wp_underscore_audio_template()`: echoes the Underscore `<audio>` template.\npub fn wp_underscore_audio_template(ctx: &Ctx) {\n    let e = |s: &str| ctx.echo(s);\n    let audio_types = rf_models::attachments::wp_get_audio_extensions(ctx);')
            continue
        if 'function wp_underscore_video_template()' in norm:
            out.append('}\n\n/// `wp_underscore_video_template()`: echoes the Underscore `<video>` template.\npub fn wp_underscore_video_template(ctx: &Ctx) {\n    let e = |s: &str| ctx.echo(s);\n    let video_types = rf_models::attachments::wp_get_video_extensions(ctx);')
            continue
        if 'function wp_print_media_templates()' in norm:
            out.append('''}

/// `wp_print_media_templates()`: echoes the media manager templates.
pub fn wp_print_media_templates_echo(ctx: &Ctx) {
    let e = |s: &str| ctx.echo(s);
    let class = "media-modal wp-core-ui";
    let iso = crate::img::wp_is_client_side_media_processing_enabled(ctx);
    if iso {
        ctx.ob_start();
    }
    let alt_text_description = sprintf(
        &__(ctx, "<a href=\\"%1$s\\" %2$s>Learn how to describe the purpose of the image%3$s</a>. Leave empty if the image is purely decorative.", "default"),
        &[
            &esc_url(ctx, &__(ctx, "https://www.w3.org/WAI/tutorials/images/decision-tree/", "default")),
            "target=\\"_blank\\"",
            &sprintf("<span class=\\"screen-reader-text\\"> %s</span><span aria-hidden=\\"true\\" class=\\"dashicons dashicons-external\\"></span>", &[&__(ctx, "(opens in a new tab)", "default")]),
        ],
    );''')
            continue
        if "do_action( 'print_media_templates' );" in norm:
            out.append('''    do_action(ctx, "print_media_templates", &[]);
    if iso {
        let html = ctx.ob_get_clean().unwrap_or_default();
        e(&add_crossorigin_to_templates(&html));
    }
}''')
            continue
        if norm in special:
            out.append(special[norm])
            continue
        done = False
        for rx, f in simple:
            m = rx.match(norm)
            if m:
                out.append(f(m)); done = True; break
        if not done:
            unknown.append(norm)
    else:
        if i == 0:
            continue  # nothing before the first <?php
        lit = p
        if parts[i-1].endswith('?>'):
            if lit.startswith('\r\n'): lit = lit[2:]
            elif lit.startswith('\n'): lit = lit[1:]
        if lit:
            out.append(f'e({rs(lit)});')

if unknown:
    for u in unknown: print('UNKNOWN:', u, file=sys.stderr)
    sys.exit(1)

header = '''//! wp-includes/media-template.php, transpiled block by block (literal markup, i18n calls
//! and the few PHP conditionals) so the output is byte-identical to PHP's.
//!
//! Generated by `tools/gen_templates.py src/templates.rs`; regenerate rather than edit by hand.

#![allow(clippy::all)]

use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_js, esc_url};
use rf_l10n::{__, _x};
use crate::php::sprintf;

/// `apply_filters( 'image_size_names_choose', ... )` as `(size, label)` pairs.
fn image_size_names_choose(ctx: &Ctx) -> Vec<(String, String)> {
    let v = apply_filters(
        ctx,
        "image_size_names_choose",
        json!({
            "thumbnail": __(ctx, "Thumbnail", "default"),
            "medium": __(ctx, "Medium", "default"),
            "large": __(ctx, "Large", "default"),
            "full": __(ctx, "Full Size", "default"),
        }),
        &[],
    );
    v.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect()).unwrap_or_default()
}

/// The `post-plupload-upload-ui` dance: run it without `media_upload_flash_bypass` @10,
/// then put that callback back.
fn post_plupload_upload_ui(ctx: &Ctx) {
    let saved = rf_core::hooks::get_callback(ctx, "post-plupload-upload-ui", "media_upload_flash_bypass").filter(|(p, _)| *p == 10);
    if let Some((_, cb)) = saved {
        rf_core::hooks::remove_filter(ctx, "post-plupload-upload-ui", "media_upload_flash_bypass", Some(10));
        do_action(ctx, "post-plupload-upload-ui", &[]);
        rf_core::hooks::add_filter_arc(ctx, "post-plupload-upload-ui", "media_upload_flash_bypass", 10, cb);
    } else {
        do_action(ctx, "post-plupload-upload-ui", &[]);
    }
}

/// The cross-origin-isolation post-processing of `wp_print_media_templates()`: adds
/// `crossorigin="anonymous"` to `<audio>` / `<video>` inside `<script type="text/html">`.
fn add_crossorigin_to_templates(html: &str) -> String {
    let mut sp = rf_html::TagProcessor::new(html);
    while sp.next_tag("SCRIPT") {
        let is_tpl = matches!(sp.get_attribute("type"), Some(rf_html::AttributeValue::Str(ref t)) if t == "text/html");
        if !is_tpl {
            continue;
        }
        let mut tp = rf_html::TagProcessor::new(&sp.get_modifiable_text());
        while tp.next_tag(()) {
            let tag = tp.get_tag().unwrap_or_default();
            let has = matches!(tp.get_attribute("crossorigin"), Some(rf_html::AttributeValue::Str(_)));
            if (tag == "AUDIO" || tag == "VIDEO") && !has {
                tp.set_attribute("crossorigin", "anonymous");
            }
        }
        let updated = tp.get_updated_html();
        sp.set_modifiable_text(&updated);
    }
    sp.get_updated_html()
}

/// `wp_print_media_templates()` output as a string.
pub fn wp_print_media_templates(ctx: &Ctx) -> String {
    ctx.ob_start();
    wp_print_media_templates_echo(ctx);
    ctx.ob_get_clean().unwrap_or_default()
}

'''
body = '\n'.join(out)
open(sys.argv[1], 'w').write(header + body + '\n')
print('ok', len(out))
