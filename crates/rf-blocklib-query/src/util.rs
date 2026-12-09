//! Small PHP-semantics helpers shared by the block render callbacks.

use rf_blocks::Block;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, Value};

/// `isset( $m[a][b]… )`: the value at `path` when every step exists and the value is not
/// `null`. Lists are indexed by numeric keys; scalars have no offsets.
pub fn get_in<'a>(m: &'a Map<String, Value>, path: &[&str]) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    let mut cur = m.get(*first)?;
    for k in rest {
        cur = match cur {
            Value::Object(o) => o.get(*k)?,
            Value::Array(a) => a.get(k.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    if cur.is_null() { None } else { Some(cur) }
}

/// The attributes array of a render callback as a map.
pub fn amap(attributes: &Value) -> &Map<String, Value> {
    static EMPTY: once_cell::sync::Lazy<Map<String, Value>> = once_cell::sync::Lazy::new(Map::new);
    attributes.as_object().unwrap_or(&EMPTY)
}

/// `isset( $attributes[…] )` value.
pub fn attr<'a>(attributes: &'a Value, path: &[&str]) -> Option<&'a Value> {
    get_in(amap(attributes), path)
}

/// `isset( $block->context[…] )` value.
pub fn bctx<'a>(block: &'a Block, path: &[&str]) -> Option<&'a Value> {
    get_in(&block.context, path)
}

/// `! empty( $v )`.
pub fn nonempty(v: Option<&Value>) -> bool {
    v.is_some_and(truthy)
}

/// PHP string conversion of an optional value (`null` → '').
pub fn s(v: Option<&Value>) -> String {
    v.map(to_php_string).unwrap_or_default()
}

/// `(int)` of an optional value (`null` → 0; non-empty arrays → 1).
pub fn int(v: Option<&Value>) -> i64 {
    match v {
        None => 0,
        Some(Value::Array(a)) => i64::from(!a.is_empty()),
        Some(Value::Object(o)) => i64::from(!o.is_empty()),
        Some(v) => value_intval(v),
    }
}

/// `$attributes['style']['elements']['link']['color']['text']` is set.
pub fn has_link_color(attributes: &Value) -> bool {
    attr(attributes, &["style", "elements", "link", "color", "text"]).is_some()
}

/// The query-page key: `query-{queryId}-page` or `query-page`.
pub fn page_key(block: &Block) -> String {
    match bctx(block, &["queryId"]) {
        Some(id) => format!("query-{}-page", to_php_string(id)),
        None => "query-page".to_string(),
    }
}

/// `empty( $_GET[ $key ] ) ? 1 : (int) $_GET[ $key ]`.
pub fn get_page(ctx: &Ctx, key: &str) -> i64 {
    let v = ctx.req.get.get(key);
    if !nonempty(v) { 1 } else { int(v) }
}

/// `$_GET[ $key ] ?? null`.
pub fn get_param<'a>(ctx: &'a Ctx, key: &str) -> Option<&'a Value> {
    ctx.req.get.get(key).filter(|v| !v.is_null())
}

/// `__( $text )` in the default text domain.
pub fn t(ctx: &Ctx, text: &str) -> String {
    rf_l10n::l10n::__(ctx, text, "default")
}

/// `_x( $text, $context )`.
pub fn tx(ctx: &Ctx, text: &str, context: &str) -> String {
    rf_l10n::l10n::_x(ctx, text, context, "default")
}

/// `_n( $single, $plural, $number )`.
pub fn tn(ctx: &Ctx, single: &str, plural: &str, n: i64) -> String {
    rf_l10n::l10n::_n(ctx, single, plural, n, "default")
}

/// `esc_html()`.
pub fn esc_html(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_html(ctx, s)
}

/// `esc_attr()`.
pub fn esc_attr(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_attr(ctx, s)
}

/// `esc_url()`.
pub fn esc_url(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_url(ctx, s)
}

/// `wp_kses_post()`.
pub fn kses_post(ctx: &Ctx, s: &str) -> String {
    rf_formatting::kses::wp_kses_post(ctx, s)
}

/// `get_block_wrapper_attributes( array( 'class' => $class ) )`.
pub fn wrapper_with_class(ctx: &Ctx, class: &str) -> String {
    let mut m = Map::new();
    m.insert("class".into(), Value::String(class.to_string()));
    rf_blocks::get_block_wrapper_attributes(ctx, &m)
}

/// `get_block_wrapper_attributes()`.
pub fn wrapper(ctx: &Ctx) -> String {
    rf_blocks::get_block_wrapper_attributes(ctx, &Map::new())
}

/// `get_block_wrapper_attributes( $extra )`.
pub fn wrapper_with(ctx: &Ctx, extra: &[(&str, String)]) -> String {
    let mut m = Map::new();
    for (k, v) in extra {
        m.insert((*k).to_string(), Value::String(v.clone()));
    }
    rf_blocks::get_block_wrapper_attributes(ctx, &m)
}

/// PHP `trim()` (default character list).
pub fn php_trim(s: &str) -> &str {
    s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}

/// `get_permalink( $post_id )` / `get_the_permalink()` — '' for `false`.
pub fn permalink(ctx: &Ctx, post_id: u64) -> String {
    rf_query::links::get_permalink_by_id(ctx, post_id).unwrap_or_default()
}

/// `get_post( $id )` (`0` = the global post, like PHP's `get_post( 0 )`).
pub fn get_post(ctx: &Ctx, id: u64) -> Option<rf_models::Post> {
    rf_query::post_template::post_by_id(ctx, id)
}

/// `get_the_title( $post_id )`: the `the_title` filter also runs for a missing post
/// (empty title, id 0).
pub fn title_of(ctx: &Ctx, post_id: u64) -> String {
    match get_post(ctx, post_id) {
        Some(p) => rf_query::post_template::get_the_title(ctx, Some(&p)),
        None => rf_core::hooks::apply_filters_str(ctx, "the_title", String::new(), &[Value::from(0)]),
    }
}

/// `get_post_field( 'post_author', $post_id )` as PHP would print it ('' when missing).
pub fn post_author_of(ctx: &Ctx, post_id: &Value) -> String {
    let id = match rf_core::php::absint(post_id) {
        0 => rf_query::global_post(ctx).map(|p| p.id).unwrap_or(0),
        id => id,
    };
    if id == 0 {
        return String::new();
    }
    match rf_models::posts::get_post_field(ctx, "post_author", id, "display") {
        Ok(v) => to_php_string(&v),
        Err(_) => String::new(),
    }
}

/// `$block->context['postId']` as an id (absint), when set.
pub fn ctx_post_id(block: &Block) -> Option<u64> {
    bctx(block, &["postId"]).map(rf_core::php::absint)
}

/// `get_query_var( 'author' )` as a string.
pub fn query_var_author(ctx: &Ctx) -> String {
    to_php_string(&rf_query::conditionals::get_query_var(ctx, "author", Value::String(String::new())))
}
