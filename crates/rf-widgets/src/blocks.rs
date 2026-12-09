//! The widget blocks: wp-includes/blocks/legacy-widget.php and widget-group.php.

use crate::state;
use crate::util::{esc_html, get, not_empty, s};
use rf_core::hooks::do_action;
use rf_core::{Ctx, Value, json};

/// `render_block_core_legacy_widget( $attributes )`.
pub fn render_block_core_legacy_widget(ctx: &Ctx, attributes: &Value) -> String {
    if let Some(id) = attributes.get("id").filter(|v| !v.is_null()) {
        let id = s(id);
        let sidebar_id = crate::api::wp_find_widgets_sidebar(ctx, &id);
        return crate::api::wp_render_widget(ctx, &id, sidebar_id.as_deref());
    }
    let id_base = get(attributes, "idBase");
    if id_base.is_null() {
        return String::new();
    }
    let id_base = s(id_base);
    let widget_key = crate::widget::get_widget_key(ctx, &id_base);
    let widget_object = crate::widget::get_widget_object(ctx, &id_base);
    let Some(widget_object) = widget_object.filter(|_| !widget_key.is_empty()) else {
        return String::new();
    };
    let inst = get(attributes, "instance");
    let instance = if !get(inst, "encoded").is_null() && !get(inst, "hash").is_null() {
        let bytes = rf_auth::crypto::php_base64_decode(&s(get(inst, "encoded")));
        let serialized = String::from_utf8_lossy(&bytes).into_owned();
        if rf_auth::salt::wp_hash(ctx, &serialized, "auth") != s(get(inst, "hash")) {
            return String::new();
        }
        rf_core::php::unserialize(&serialized).unwrap_or(Value::Bool(false))
    } else {
        json!([])
    };
    let args = json!({"widget_id": widget_object.id(), "widget_name": widget_object.name});
    ctx.ob_start();
    crate::api::the_widget(ctx, &widget_key, &instance, &args);
    ctx.ob_get_clean().unwrap_or_default()
}

/// `render_block_core_widget_group( $attributes, $content, $block )`.
pub fn render_block_core_widget_group(ctx: &Ctx, attributes: &Value, block: &rf_blocks::Block) -> String {
    let being = state::with(ctx, |st| st.sidebar_being_rendered.as_ref().and_then(|id| st.registered_sidebars.get(id).cloned()));
    let (before_title, after_title) = match being {
        Some(sb) => (sb.get("before_title").map(s).unwrap_or_default(), sb.get("after_title").map(s).unwrap_or_default()),
        None => ("<h2 class=\"widget-title\">".to_string(), "</h2>".to_string()),
    };
    let mut html = String::new();
    if not_empty(attributes, "title") {
        html.push_str(&format!("{before_title}{}{after_title}", esc_html(ctx, &s(get(attributes, "title")))));
    }
    html.push_str("<div class=\"wp-widget-group__inner-blocks\">");
    let mut inner = block.inner_blocks.clone();
    for i in 0..inner.len() {
        if let Some(b) = inner.get(ctx, i) {
            html.push_str(&b.render(ctx));
        }
    }
    html.push_str("</div>");
    html
}

/// `note_sidebar_being_rendered( $index )` (on `dynamic_sidebar_before`).
pub fn note_sidebar_being_rendered(ctx: &Ctx, index: &Value) {
    let index = s(index);
    state::with_mut(ctx, |st| st.sidebar_being_rendered = Some(index));
}

/// `discard_sidebar_being_rendered()` (on `dynamic_sidebar_after`).
pub fn discard_sidebar_being_rendered(ctx: &Ctx) {
    state::with_mut(ctx, |st| st.sidebar_being_rendered = None);
}

const PREVIEW_STYLE: &str = "\t\t<style>\n\t\t\t/* Reset theme styles */\n\t\t\thtml, body, #page, #content {\n\t\t\t\tpadding: 0 !important;\n\t\t\t\tmargin: 0 !important;\n\t\t\t}\n\n\t\t\t/* Hide root level text nodes */\n\t\t\tbody {\n\t\t\t\tfont-size: 0 !important;\n\t\t\t}\n\n\t\t\t/* Hide non-widget elements */\n\t\t\tbody *:not(#page):not(#content):not(.widget):not(.widget *) {\n\t\t\t\tdisplay: none !important;\n\t\t\t\tfont-size: 0 !important;\n\t\t\t\theight: 0 !important;\n\t\t\t\tleft: -9999px !important;\n\t\t\t\tmax-height: 0 !important;\n\t\t\t\tmax-width: 0 !important;\n\t\t\t\topacity: 0 !important;\n\t\t\t\tpointer-events: none !important;\n\t\t\t\tposition: absolute !important;\n\t\t\t\ttop: -9999px !important;\n\t\t\t\ttransform: translate(-9999px, -9999px) !important;\n\t\t\t\tvisibility: hidden !important;\n\t\t\t\tz-index: -999 !important;\n\t\t\t}\n\n\t\t\t/* Restore widget font-size */\n\t\t\t.widget {\n\t\t\t\tfont-size: var(--global--font-size-base);\n\t\t\t}\n\t\t</style>\n\t</head>\n\t<body ";

/// `handle_legacy_widget_preview_iframe()` (on `admin_init` @20): prints the preview
/// document and exits ([`Ctx::exit`]) when `$_GET['legacy-widget-preview']` is set.
pub fn handle_legacy_widget_preview_iframe(ctx: &Ctx) {
    let preview = get(&ctx.req.get, "legacy-widget-preview").clone();
    if !rf_core::php::truthy(&preview) {
        return;
    }
    if !crate::util::current_user_can(ctx, "edit_theme_options") {
        return;
    }
    ctx.define("IFRAME_REQUEST", json!(true));
    ctx.echo("\t<!doctype html>\n\t<html ");
    rf_core::bloginfo::language_attributes(ctx, "html");
    ctx.echo(">\n\t<head>\n\t\t<meta charset=\"");
    rf_core::bloginfo::bloginfo(ctx, "charset");
    ctx.echo("\" />\n\t\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />\n\t\t<link rel=\"profile\" href=\"https://gmpg.org/xfn/11\" />\n\t\t");
    do_action(ctx, "wp_head", &[]);
    ctx.echo(PREVIEW_STYLE);
    rf_query::post_template::body_class(ctx, &Value::String(String::new()));
    ctx.echo(">\n\t\t<div id=\"page\" class=\"site\">\n\t\t\t<div id=\"content\" class=\"site-content\">\n\t\t\t\t");
    let rendered = rf_blocks::get_block_type(ctx, "core/legacy-widget").map(|bt| bt.render(ctx, &preview, "")).unwrap_or_default();
    ctx.echo(&rendered);
    ctx.echo("\t\t\t</div><!-- #content -->\n\t\t</div><!-- #page -->\n\t\t");
    do_action(ctx, "wp_footer", &[]);
    ctx.echo("\t</body>\n\t</html>\n\t");
    ctx.exit(None);
}
