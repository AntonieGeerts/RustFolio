//! `core/term-template`, `core/term-name`, `core/term-count` and `core/term-description`
//! (wp-includes/blocks/term-*.php).

use crate::post_template::render_item_with_context;
use crate::util::{attr, bctx, esc_attr, esc_url, int, nonempty, wrapper, wrapper_with_class};
use rf_blocks::Block;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Value, json};
use rf_models::Term;
use rf_models::terms::query::{TermQuery, TermsResult};
use rf_query::QueriedObject;

/// `render_block_core_term_template( $attributes, $content, $block )`.
pub fn render_block_core_term_template(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let Some(query) = bctx(block, &["termQuery"]).filter(|v| truthy(v)) else { return String::new() };
    let q = |k: &str| query.get(k).cloned().unwrap_or(Value::Null);
    let mut query_args = Map::new();
    query_args.insert("number".into(), q("perPage"));
    query_args.insert("order".into(), q("order"));
    query_args.insert("orderby".into(), q("orderBy"));
    query_args.insert("hide_empty".into(), q("hideEmpty"));

    let inherit_query = query.get("inherit").is_some_and(truthy)
        && (rf_query::conditionals::is_tax(ctx, &Value::Null, &Value::Null)
            || rf_query::conditionals::is_category(ctx, &Value::Null)
            || rf_query::conditionals::is_tag(ctx, &Value::Null));
    if inherit_query {
        // Get the current term and taxonomy from the queried object.
        let queried = match rf_query::conditionals::get_queried_object(ctx) {
            Some(QueriedObject::Term(t)) => t,
            _ => return String::new(),
        };
        // For hierarchical taxonomies, show children of the current term. For
        // non-hierarchical taxonomies, show all terms (don't set parent).
        if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &queried.taxonomy) {
            if nonempty(query.get("showNested")) {
                query_args.insert("child_of".into(), json!(queried.term_id));
            } else {
                query_args.insert("parent".into(), json!(queried.term_id));
            }
        }
        query_args.insert("taxonomy".into(), json!(queried.taxonomy));
    } else {
        // If not inheriting set `taxonomy` from the block attribute.
        query_args.insert("taxonomy".into(), q("taxonomy"));
        // If we are including specific terms we ignore `showNested` argument.
        if nonempty(query.get("include")) {
            let mut ids: Vec<i64> = Vec::new();
            let include = q("include");
            let vals: Vec<Value> = match include {
                Value::Array(a) => a,
                Value::Object(o) => o.into_iter().map(|(_, v)| v).collect(),
                other => vec![other],
            };
            for v in vals {
                let i = rf_core::php::value_intval(&v);
                if !ids.contains(&i) {
                    ids.push(i);
                }
            }
            query_args.insert("include".into(), json!(ids));
            query_args.insert("orderby".into(), json!("include"));
            query_args.insert("order".into(), json!("asc"));
        } else if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &to_php_string(&q("taxonomy"))) && !nonempty(query.get("showNested")) {
            // We set parent only when inheriting from the taxonomy archive context or not
            // showing nested terms, otherwise nested terms are not displayed.
            query_args.insert("parent".into(), json!(0));
        }
    }

    let mut terms_query = TermQuery::new();
    let terms = match terms_query.query(ctx, &Value::Object(query_args)) {
        Ok(TermsResult::Terms(t)) => t,
        _ => Vec::new(),
    };
    if terms.is_empty() {
        return String::new();
    }

    let mut content = String::new();
    for term in &terms {
        let block_content = render_item_with_context(
            ctx,
            block,
            "render_block_core_term_template::filter_block_context",
            vec![("termId", json!(term.term_id)), ("taxonomy", json!(term.taxonomy))],
        );
        // Wrap the render inner blocks in a `li` element with the appropriate term classes.
        let term_classes = format!("wp-block-term term-{} {} taxonomy-{}", term.term_id, term.taxonomy, term.taxonomy);
        content.push_str(&format!("<li class=\"{}\">{block_content}</li>", esc_attr(ctx, &term_classes)));
    }

    let classnames = if crate::util::has_link_color(attributes) { "has-link-color" } else { "" };
    let wrapper_attributes = wrapper_with_class(ctx, classnames);
    format!("<ul {wrapper_attributes}>{content}</ul>")
}

/// The term from the block context (`termId` + `taxonomy`) or the queried term.
fn context_or_queried_term(ctx: &Ctx, block: &Block) -> Option<Term> {
    if let (Some(id), Some(tax)) = (bctx(block, &["termId"]), bctx(block, &["taxonomy"])) {
        rf_models::terms::get_term(ctx, rf_core::php::absint(id), &to_php_string(tax)).ok().flatten()
    } else {
        match rf_query::conditionals::get_queried_object(ctx) {
            Some(QueriedObject::Term(t)) => Some(t),
            _ => None,
        }
    }
}

/// `render_block_core_term_name( $attributes, $content, $block )`.
pub fn render_block_core_term_name(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let Some(term) = context_or_queried_term(ctx, block) else { return String::new() };
    let mut term_name = term.name.clone();
    let level = attr(attributes, &["level"]).cloned().unwrap_or(json!(0));
    let tag_name = if level.is_i64() && level.as_i64() == Some(0) { "p".to_string() } else { format!("h{}", int(Some(&level))) };
    if attr(attributes, &["isLink"]).is_some_and(truthy) {
        let term_link = rf_query::links::get_term_link(ctx, &term);
        term_name = format!("<a href=\"{}\">{term_name}</a>", esc_url(ctx, &term_link));
    }
    let mut classes = Vec::new();
    if let Some(a) = attr(attributes, &["textAlign"]) {
        classes.push(format!("has-text-align-{}", to_php_string(a)));
    }
    if crate::util::has_link_color(attributes) {
        classes.push("has-link-color".to_string());
    }
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    format!("<{tag_name} {wrapper_attributes}>{term_name}</{tag_name}>")
}

/// `render_block_core_term_count( $attributes, $content, $block )`.
pub fn render_block_core_term_count(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let Some(term) = context_or_queried_term(ctx, block) else { return String::new() };
    let count = term.count;
    let term_count = match attr(attributes, &["bracketType"]).map(to_php_string).as_deref() {
        Some("round") => format!("({count})"),
        Some("square") => format!("[{count}]"),
        Some("curly") => format!("{{{count}}}"),
        Some("angle") => format!("<{count}>"),
        _ => count.to_string(),
    };
    let wrapper_attributes = wrapper(ctx);
    format!("<div {wrapper_attributes}>{term_count}</div>")
}

/// `render_block_core_term_description( $attributes, $content, $block )`.
pub fn render_block_core_term_description(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let mut term_description = String::new();
    if let (Some(id), Some(tax)) = (bctx(block, &["termId"]), bctx(block, &["taxonomy"])) {
        if let Some(term) = rf_models::terms::get_term(ctx, rf_core::php::absint(id), &to_php_string(tax)).ok().flatten() {
            term_description = term.description;
        }
    } else if rf_query::conditionals::is_category(ctx, &Value::Null)
        || rf_query::conditionals::is_tag(ctx, &Value::Null)
        || rf_query::conditionals::is_tax(ctx, &Value::Null, &Value::Null)
    {
        term_description = rf_query::category_template::term_description(ctx, 0);
    }
    if term_description.is_empty() || term_description == "0" {
        return String::new();
    }
    let mut classes = Vec::new();
    if let Some(a) = attr(attributes, &["textAlign"]) {
        classes.push(format!("has-text-align-{}", to_php_string(a)));
    }
    if crate::util::has_link_color(attributes) {
        classes.push("has-link-color".to_string());
    }
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    format!("<div {wrapper_attributes}>{term_description}</div>")
}
