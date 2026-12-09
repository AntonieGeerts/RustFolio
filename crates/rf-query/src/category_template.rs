//! wp-includes/category-template.php: category / tag / term template tags, the category
//! list and dropdown, the tag cloud and term descriptions.
//!
//! `post_id: u64` arguments use `0` for "the global `$post`" (PHP `false` / `0` / `null`).

use crate::conditionals as c;
use crate::links::{
    get_category_link, get_permalink_by_id, get_post_type_archive_link, get_term_link,
};
use crate::query::QueriedObject;
use crate::state::global_post;
use crate::util::{
    arr, empty, empty_key, get, get_s, isset, strnatcasecmp, vs, wp_parse_id_list,
    wp_validate_boolean,
};
use crate::walker::{WalkerCategory, WalkerCategoryDropdown, walk};
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::{float_to_string, truthy, value_intval};
use rf_core::util::wp_parse_args;
use rf_core::{Ctx, Map, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url};
use rf_l10n::__;
use rf_models::Term;
use rf_models::terms::term_to_value;

fn post_id_or_global(ctx: &Ctx, post_id: u64) -> u64 {
    if post_id != 0 {
        post_id
    } else {
        global_post(ctx).map(|p| p.id).unwrap_or(0)
    }
}

fn obj(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// A term argument (`$term` / `$category` / `$tag`) as the list `is_object_in_term()` takes.
fn term_list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        v if empty(v) => Vec::new(),
        v => vec![v.clone()],
    }
}

/// `get_category_parents( $category_id, $link, $separator, $nicename )`.
pub fn get_category_parents(
    ctx: &Ctx,
    category_id: u64,
    link: bool,
    separator: &str,
    nicename: bool,
) -> String {
    let args = json!({"separator": separator, "link": link, "format": if nicename { "slug" } else { "name" }});
    get_term_parents_list(ctx, category_id, "category", &args)
}

/// `get_term_parents_list( $term_id, $taxonomy, $args )` (errors → '').
pub fn get_term_parents_list(ctx: &Ctx, term_id: u64, taxonomy: &str, args: &Value) -> String {
    let mut list = String::new();
    let Some(term) = rf_models::terms::get_term(ctx, term_id, taxonomy)
        .ok()
        .flatten()
    else {
        return list;
    };
    let a = obj(&wp_parse_args(
        args,
        &json!({"format": "name", "separator": "/", "link": true, "inclusive": true}),
    ));
    let link = wp_validate_boolean(&get(&a, "link"));
    let inclusive = wp_validate_boolean(&get(&a, "inclusive"));
    let sep = get_s(&a, "separator");
    let mut parents = rf_models::terms::get_ancestors(ctx, term.term_id, taxonomy, "taxonomy")
        .unwrap_or_default();
    if inclusive {
        parents.insert(0, term.term_id);
    }
    for id in parents.into_iter().rev() {
        let Some(p) = rf_models::terms::get_term(ctx, id, taxonomy).ok().flatten() else {
            continue;
        };
        let name = if get_s(&a, "format") == "slug" {
            p.slug.clone()
        } else {
            p.name.clone()
        };
        if link {
            list.push_str(&format!(
                "<a href=\"{}\">{name}</a>{sep}",
                esc_url(ctx, &get_term_link(ctx, &p))
            ));
        } else {
            list.push_str(&format!("{name}{sep}"));
        }
    }
    list
}

/// `get_the_category( $post_id )` (`0` = global post).
pub fn get_the_category(ctx: &Ctx, post_id: u64) -> Vec<Term> {
    rf_models::terms::get_the_category(ctx, post_id_or_global(ctx, post_id)).unwrap_or_default()
}

/// `get_the_category_by_ID( $cat_id )`.
pub fn get_the_category_by_id(ctx: &Ctx, cat_id: u64) -> String {
    rf_models::terms::get_term(ctx, cat_id, "")
        .ok()
        .flatten()
        .map(|t| t.name)
        .unwrap_or_default()
}

/// `get_the_category_list( $separator, $parents, $post_id )`.
pub fn get_the_category_list(ctx: &Ctx, separator: &str, parents: &str, post_id: u64) -> String {
    let pid = post_id_or_global(ctx, post_id);
    let pt = rf_models::posts::get_post_type(ctx, pid)
        .ok()
        .flatten()
        .unwrap_or_default();
    let fargs = [json!(separator), json!(parents)];
    if !rf_models::posts::is_object_in_taxonomy(ctx, &pt, "category") {
        return apply_filters_str(ctx, "the_category", "", &fargs);
    }
    let cats = get_the_category(ctx, post_id);
    let cv = Value::Array(
        cats.iter()
            .map(rf_models::terms::category_to_value)
            .collect(),
    );
    let pidv = if post_id == 0 {
        Value::Bool(false)
    } else {
        json!(post_id)
    };
    let f = apply_filters(ctx, "the_category_list", cv.clone(), &[pidv]);
    let cats: Vec<Term> = if f == cv {
        cats
    } else {
        arr(&f)
            .iter()
            .filter_map(rf_models::terms::term_from_value)
            .collect()
    };
    if cats.is_empty() {
        return apply_filters_str(
            ctx,
            "the_category",
            __(ctx, "Uncategorized", "default"),
            &fargs,
        );
    }
    let rel = if crate::links::provider(ctx).using_permalinks(ctx) {
        "rel=\"category tag\""
    } else {
        "rel=\"category\""
    };
    let parents = parents.to_lowercase();
    let mut list = String::new();
    let href = |c: &Term| esc_url(ctx, &get_category_link(ctx, c.term_id));
    if separator.is_empty() {
        list.push_str("<ul class=\"post-categories\">");
        for c in &cats {
            list.push_str("\n\t<li>");
            match parents.as_str() {
                "multiple" => {
                    if c.parent != 0 {
                        list.push_str(&get_category_parents(ctx, c.parent, true, separator, false));
                    }
                    list.push_str(&format!(
                        "<a href=\"{}\" {rel}>{}</a></li>",
                        href(c),
                        c.name
                    ));
                }
                "single" => {
                    list.push_str(&format!("<a href=\"{}\"  {rel}>", href(c)));
                    if c.parent != 0 {
                        list.push_str(&get_category_parents(
                            ctx, c.parent, false, separator, false,
                        ));
                    }
                    list.push_str(&format!("{}</a></li>", c.name));
                }
                _ => list.push_str(&format!(
                    "<a href=\"{}\" {rel}>{}</a></li>",
                    href(c),
                    c.name
                )),
            }
        }
        list.push_str("</ul>");
    } else {
        for (i, c) in cats.iter().enumerate() {
            if i > 0 {
                list.push_str(separator);
            }
            match parents.as_str() {
                "multiple" => {
                    if c.parent != 0 {
                        list.push_str(&get_category_parents(ctx, c.parent, true, separator, false));
                    }
                    list.push_str(&format!("<a href=\"{}\" {rel}>{}</a>", href(c), c.name));
                }
                "single" => {
                    list.push_str(&format!("<a href=\"{}\" {rel}>", href(c)));
                    if c.parent != 0 {
                        list.push_str(&get_category_parents(
                            ctx, c.parent, false, separator, false,
                        ));
                    }
                    list.push_str(&format!("{}</a>", c.name));
                }
                _ => list.push_str(&format!("<a href=\"{}\" {rel}>{}</a>", href(c), c.name)),
            }
        }
    }
    apply_filters_str(ctx, "the_category", list, &fargs)
}

/// `the_category( $separator, $parents, $post_id )`.
pub fn the_category(ctx: &Ctx, separator: &str, parents: &str, post_id: u64) {
    ctx.echo(&get_the_category_list(ctx, separator, parents, post_id));
}

/// `has_term( $term, $taxonomy, $post )` (`post_id` 0 = global post).
pub fn has_term(ctx: &Ctx, term: &Value, taxonomy: &str, post_id: u64) -> bool {
    let pid = post_id_or_global(ctx, post_id);
    if pid == 0 {
        return false;
    }
    rf_models::terms::has_term(ctx, &term_list(term), taxonomy, pid).unwrap_or(false)
}

/// `has_category( $category, $post )`.
pub fn has_category(ctx: &Ctx, category: &Value, post_id: u64) -> bool {
    has_term(ctx, category, "category", post_id)
}

/// `has_tag( $tag, $post )`.
pub fn has_tag(ctx: &Ctx, tag: &Value, post_id: u64) -> bool {
    has_term(ctx, tag, "post_tag", post_id)
}

/// `in_category( $category, $post )`.
pub fn in_category(ctx: &Ctx, category: &Value, post_id: u64) -> bool {
    if empty(category) {
        return false;
    }
    has_category(ctx, category, post_id)
}

/// `term_description( $term )` (`0` = the queried term on term archives).
pub fn term_description(ctx: &Ctx, term_id: u64) -> String {
    let mut id = term_id;
    if id == 0
        && (c::is_tax(ctx, &Value::Null, &Value::Null)
            || c::is_tag(ctx, &Value::Null)
            || c::is_category(ctx, &Value::Null))
        && let Some(QueriedObject::Term(t)) = c::get_queried_object(ctx)
    {
        id = t.term_id;
    }
    vs(
        &rf_models::terms::get_term_field(ctx, "description", id, "", "display")
            .unwrap_or_default(),
    )
}

/// `category_description( $category )`.
pub fn category_description(ctx: &Ctx, category: u64) -> String {
    term_description(ctx, category)
}

/// `tag_description( $tag )`.
pub fn tag_description(ctx: &Ctx, tag: u64) -> String {
    term_description(ctx, tag)
}

/// `get_the_terms( $post, $taxonomy )`: `None` = `false` (no post, no terms or error).
pub fn get_the_terms(ctx: &Ctx, post_id: u64, taxonomy: &str) -> Option<Vec<Term>> {
    let pid = post_id_or_global(ctx, post_id);
    rf_models::terms::get_the_terms(ctx, pid, taxonomy)
        .ok()?
        .ok()?
}

/// `get_the_tags( $post )`.
pub fn get_the_tags(ctx: &Ctx, post_id: u64) -> Option<Vec<Term>> {
    rf_models::terms::get_the_tags(ctx, post_id_or_global(ctx, post_id))
        .ok()
        .flatten()
}

/// `get_the_term_list( $post_id, $taxonomy, $before, $sep, $after )`: `None` = `false`.
pub fn get_the_term_list(
    ctx: &Ctx,
    post_id: u64,
    taxonomy: &str,
    before: &str,
    sep: &str,
    after: &str,
) -> Option<String> {
    let terms = get_the_terms(ctx, post_id, taxonomy)?;
    let links: Vec<Value> = terms
        .iter()
        .map(|t| {
            json!(format!(
                "<a href=\"{}\" rel=\"tag\">{}</a>",
                esc_url(ctx, &get_term_link(ctx, t)),
                t.name
            ))
        })
        .collect();
    let links = apply_filters(
        ctx,
        &format!("term_links-{taxonomy}"),
        Value::Array(links),
        &[],
    );
    Some(format!(
        "{before}{}{after}",
        arr(&links).iter().map(vs).collect::<Vec<_>>().join(sep)
    ))
}

/// `get_the_tag_list( $before, $sep, $after, $post_id )` (`None` = `false`: no tags).
pub fn get_the_tag_list(
    ctx: &Ctx,
    before: &str,
    sep: &str,
    after: &str,
    post_id: u64,
) -> Option<String> {
    let l = match get_the_term_list(ctx, post_id, "post_tag", before, sep, after) {
        Some(s) => json!(s),
        None => Value::Bool(false),
    };
    match apply_filters(
        ctx,
        "the_tags",
        l,
        &[json!(before), json!(sep), json!(after), json!(post_id)],
    ) {
        Value::Bool(false) | Value::Null => None,
        v => Some(vs(&v)),
    }
}

/// `the_tags( $before, $sep, $after )` (`before = None` = "Tags: ").
pub fn the_tags(ctx: &Ctx, before: Option<&str>, sep: &str, after: &str) {
    let before = before
        .map(str::to_string)
        .unwrap_or_else(|| format!("{} ", __(ctx, "Tags:", "default")));
    ctx.echo(&get_the_tag_list(ctx, &before, sep, after, 0).unwrap_or_default());
}

/// `the_terms( $post_id, $taxonomy, $before, $sep, $after )`.
pub fn the_terms(ctx: &Ctx, post_id: u64, taxonomy: &str, before: &str, sep: &str, after: &str) {
    let l = match get_the_term_list(ctx, post_id, taxonomy, before, sep, after) {
        Some(s) => json!(s),
        None => Value::Bool(false),
    };
    let out = apply_filters(
        ctx,
        "the_terms",
        l,
        &[json!(taxonomy), json!(before), json!(sep), json!(after)],
    );
    ctx.echo(&vs(&out));
}

/// `walk_category_tree( $categories, $depth, $args )` with `Walker_Category`.
pub fn walk_category_tree(
    ctx: &Ctx,
    categories: &[Term],
    depth: i64,
    args: &Map<String, Value>,
) -> String {
    let mut a = args.clone();
    if let Some(mut w) = crate::walker::custom_term_walker(ctx, args) {
        return walk(&mut *w, ctx, categories, depth, &mut a, &[]);
    }
    walk(
        &mut WalkerCategory::default(),
        ctx,
        categories,
        depth,
        &mut a,
        &[],
    )
}

/// `walk_category_dropdown_tree( $categories, $depth, $args )` with `Walker_CategoryDropdown`.
pub fn walk_category_dropdown_tree(
    ctx: &Ctx,
    categories: &[Term],
    depth: i64,
    args: &Map<String, Value>,
) -> String {
    let mut a = args.clone();
    if let Some(mut w) = crate::walker::custom_term_walker(ctx, args) {
        return walk(&mut *w, ctx, categories, depth, &mut a, &[]);
    }
    walk(
        &mut WalkerCategoryDropdown::default(),
        ctx,
        categories,
        depth,
        &mut a,
        &[],
    )
}

/// `wp_dropdown_categories( $args )` — returns the markup (echoed too when `echo`).
pub fn wp_dropdown_categories(ctx: &Ctx, args: &Value) -> String {
    let selected = if c::is_category(ctx, &Value::Null) {
        c::get_query_var(ctx, "cat", json!(""))
    } else {
        json!(0)
    };
    let defaults = json!({
        "show_option_all": "", "show_option_none": "", "orderby": "id", "order": "ASC",
        "show_count": 0, "hide_empty": 1, "child_of": 0, "exclude": "", "echo": 1,
        "selected": selected, "hierarchical": 0, "name": "cat", "id": "", "class": "postform",
        "depth": 0, "tab_index": 0, "taxonomy": "category", "hide_if_empty": false,
        "option_none_value": -1, "value_field": "term_id", "required": false, "aria_describedby": "",
    });
    let mut args = args.clone();
    if let Value::Object(m) = &mut args
        && m.get("type").and_then(Value::as_str) == Some("link")
    {
        m.insert("taxonomy".into(), json!("link_category"));
    }
    let mut pa = obj(&wp_parse_args(&args, &defaults));
    let none_value = get(&pa, "option_none_value");
    if !isset(&pa, "pad_counts")
        && truthy(&get(&pa, "show_count"))
        && truthy(&get(&pa, "hierarchical"))
    {
        pa.insert("pad_counts".into(), json!(true));
    }
    let tab_index = get(&pa, "tab_index");
    let tab_attr = if value_intval(&tab_index) > 0 {
        format!(" tabindex=\"{}\"", vs(&tab_index))
    } else {
        String::new()
    };
    let mut gta = pa.clone();
    gta.shift_remove("name");
    let cats: Vec<Term> = match rf_models::terms::query::get_terms(ctx, &Value::Object(gta)) {
        Ok(Ok(rf_models::terms::query::TermsResult::Terms(t))) => t,
        _ => Vec::new(),
    };
    let name = esc_attr(ctx, &get_s(&pa, "name"));
    let class = esc_attr(ctx, &get_s(&pa, "class"));
    let id = if truthy(&get(&pa, "id")) {
        esc_attr(ctx, &get_s(&pa, "id"))
    } else {
        name.clone()
    };
    let required = if truthy(&get(&pa, "required")) {
        "required"
    } else {
        ""
    };
    let aria = if truthy(&get(&pa, "aria_describedby")) {
        format!(
            " aria-describedby=\"{}\"",
            esc_attr(ctx, &get_s(&pa, "aria_describedby"))
        )
    } else {
        String::new()
    };
    let hide_if_empty = truthy(&get(&pa, "hide_if_empty"));
    let mut output = if !hide_if_empty || !cats.is_empty() {
        format!("<select {required} name='{name}' id='{id}' class='{class}'{tab_attr}{aria}>\n")
    } else {
        String::new()
    };
    if cats.is_empty() && !hide_if_empty && !empty_key(&pa, "show_option_none") {
        let son = vs(&apply_filters(
            ctx,
            "list_cats",
            get(&pa, "show_option_none"),
            &[Value::Null],
        ));
        output.push_str(&format!(
            "\t<option value='{}' selected='selected'>{son}</option>\n",
            esc_attr(ctx, &vs(&none_value))
        ));
    }
    if !cats.is_empty() {
        if truthy(&get(&pa, "show_option_all")) {
            let soa = vs(&apply_filters(
                ctx,
                "list_cats",
                get(&pa, "show_option_all"),
                &[Value::Null],
            ));
            let sel = if get_s(&pa, "selected") == "0" {
                " selected='selected'"
            } else {
                ""
            };
            output.push_str(&format!("\t<option value='0'{sel}>{soa}</option>\n"));
        }
        if truthy(&get(&pa, "show_option_none")) {
            let son = vs(&apply_filters(
                ctx,
                "list_cats",
                get(&pa, "show_option_none"),
                &[Value::Null],
            ));
            let sel = if vs(&none_value) == get_s(&pa, "selected") {
                " selected='selected'"
            } else {
                ""
            };
            output.push_str(&format!(
                "\t<option value='{}'{sel}>{son}</option>\n",
                esc_attr(ctx, &vs(&none_value))
            ));
        }
        let depth = if truthy(&get(&pa, "hierarchical")) {
            value_intval(&get(&pa, "depth"))
        } else {
            -1
        };
        output.push_str(&walk_category_dropdown_tree(ctx, &cats, depth, &pa));
    }
    if !hide_if_empty || !cats.is_empty() {
        output.push_str("</select>\n");
    }
    let output = apply_filters_str(
        ctx,
        "wp_dropdown_cats",
        output,
        &[Value::Object(pa.clone())],
    );
    if truthy(&get(&pa, "echo")) {
        ctx.echo(&output);
    }
    output
}

/// `wp_list_categories( $args )`: `None` = `false` (unknown taxonomy). The markup is
/// echoed when `echo` is truthy and returned in every case.
pub fn wp_list_categories(ctx: &Ctx, args: &Value) -> Option<String> {
    let defaults = json!({
        "child_of": 0, "current_category": 0, "depth": 0, "echo": 1, "exclude": "",
        "exclude_tree": "", "feed": "", "feed_image": "", "feed_type": "", "hide_empty": 1,
        "hide_title_if_empty": false, "hierarchical": true, "order": "ASC", "orderby": "name",
        "separator": "<br />", "show_count": 0, "show_option_all": "",
        "show_option_none": __(ctx, "No categories", "default"), "style": "list",
        "taxonomy": "category", "title_li": __(ctx, "Categories", "default"), "use_desc_for_title": 0,
    });
    let mut pa = obj(&wp_parse_args(args, &defaults));
    if !isset(&pa, "pad_counts")
        && truthy(&get(&pa, "show_count"))
        && truthy(&get(&pa, "hierarchical"))
    {
        pa.insert("pad_counts".into(), json!(true));
    }
    if truthy(&get(&pa, "hierarchical")) {
        let mut tree: Vec<u64> = Vec::new();
        if truthy(&get(&pa, "exclude_tree")) {
            tree.extend(wp_parse_id_list(&get(&pa, "exclude_tree")));
        }
        if truthy(&get(&pa, "exclude")) {
            tree.extend(wp_parse_id_list(&get(&pa, "exclude")));
        }
        pa.insert("exclude_tree".into(), json!(tree));
        pa.insert("exclude".into(), json!(""));
    }
    let taxonomy = get_s(&pa, "taxonomy");
    if !isset(&pa, "class") {
        pa.insert(
            "class".into(),
            json!(if taxonomy == "category" {
                "categories".to_string()
            } else {
                taxonomy.clone()
            }),
        );
    }
    if !rf_models::taxonomies::taxonomy_exists(ctx, &taxonomy) {
        return None;
    }
    let show_all = get(&pa, "show_option_all");
    let show_none = get(&pa, "show_option_none");
    let cats =
        rf_models::terms::get_categories(ctx, &Value::Object(pa.clone())).unwrap_or_default();
    let list = get_s(&pa, "style") == "list";
    let title = truthy(&get(&pa, "title_li"))
        && list
        && (!cats.is_empty() || !truthy(&get(&pa, "hide_title_if_empty")));
    let mut output = String::new();
    if title {
        output = format!(
            "<li class=\"{}\">{}<ul>",
            esc_attr(ctx, &get_s(&pa, "class")),
            get_s(&pa, "title_li")
        );
    }
    if cats.is_empty() {
        if !empty(&show_none) {
            if list {
                output.push_str(&format!(
                    "<li class=\"cat-item-none\">{}</li>",
                    vs(&show_none)
                ));
            } else {
                output.push_str(&vs(&show_none));
            }
        }
    } else {
        if !empty(&show_all) {
            let mut posts_page = String::new();
            if let Some(t) = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy)
                && !t.object_type.iter().any(|o| o == "post" || o == "page")
            {
                for ot in &t.object_type {
                    if let Some(pto) = rf_models::post_types::get_post_type_object(ctx, ot)
                        && !empty(&pto.has_archive)
                    {
                        posts_page = get_post_type_archive_link(ctx, ot).unwrap_or_default();
                        break;
                    }
                }
            }
            if posts_page.is_empty() {
                let pfp = get_option(ctx, "page_for_posts");
                if get_option_str(ctx, "show_on_front") == "page" && truthy(&pfp) {
                    posts_page = get_permalink_by_id(ctx, value_intval(&pfp).max(0) as u64)
                        .unwrap_or_default();
                } else {
                    posts_page = rf_core::links::home_url(ctx, "/");
                }
            }
            let posts_page = esc_url(ctx, &posts_page);
            if list {
                output.push_str(&format!(
                    "<li class='cat-item-all'><a href='{posts_page}'>{}</a></li>",
                    vs(&show_all)
                ));
            } else {
                output.push_str(&format!("<a href='{posts_page}'>{}</a>", vs(&show_all)));
            }
        }
        if empty_key(&pa, "current_category")
            && (c::is_category(ctx, &Value::Null)
                || c::is_tax(ctx, &Value::Null, &Value::Null)
                || c::is_tag(ctx, &Value::Null))
            && let Some(QueriedObject::Term(t)) = c::get_queried_object(ctx)
            && t.taxonomy == taxonomy
        {
            pa.insert(
                "current_category".into(),
                json!(c::get_queried_object_id(ctx)),
            );
        }
        let depth = if truthy(&get(&pa, "hierarchical")) {
            value_intval(&get(&pa, "depth"))
        } else {
            -1
        };
        output.push_str(&walk_category_tree(ctx, &cats, depth, &pa));
    }
    if title {
        output.push_str("</ul></li>");
    }
    let html = apply_filters_str(
        ctx,
        "wp_list_categories",
        output,
        std::slice::from_ref(args),
    );
    if truthy(&get(&pa, "echo")) {
        ctx.echo(&html);
    }
    Some(html)
}

/// One tag-cloud entry: the term and its link (`$tag->link`).
#[derive(Debug, Clone)]
pub struct TagCloudItem {
    pub term: Term,
    pub link: String,
}

fn item_to_value(i: &TagCloudItem) -> Value {
    let mut v = term_to_value(&i.term);
    if let Value::Object(m) = &mut v {
        m.insert("link".into(), json!(i.link));
        m.insert("id".into(), json!(i.term.term_id));
    }
    v
}

fn item_from_value(v: &Value) -> Option<TagCloudItem> {
    let term = rf_models::terms::term_from_value(v)?;
    Some(TagCloudItem {
        link: v.get("link").map(vs).unwrap_or_default(),
        term,
    })
}

/// `default_topic_count_scale( $count )`.
pub fn default_topic_count_scale(count: i64) -> i64 {
    ((count as f64 + 1.0).log10() * 100.0).round() as i64
}

/// `wp_tag_cloud( $args )`: `None` = no tags (PHP returns nothing). The result (a string,
/// or an array of links for `format => array`) is echoed when `echo` is truthy and the
/// format is not `array`, and returned in every case.
pub fn wp_tag_cloud(ctx: &Ctx, args: &Value) -> Option<Value> {
    let defaults = json!({
        "smallest": 8, "largest": 22, "unit": "pt", "number": 45, "format": "flat",
        "separator": "\n", "orderby": "name", "order": "ASC", "exclude": "", "include": "",
        "link": "view", "taxonomy": "post_tag", "post_type": "", "echo": true, "show_count": 0,
    });
    let a = obj(&wp_parse_args(args, &defaults));
    let mut ta = a.clone();
    ta.insert("orderby".into(), json!("count"));
    ta.insert("order".into(), json!("DESC"));
    let tags: Vec<Term> = match rf_models::terms::query::get_terms(ctx, &Value::Object(ta)) {
        Ok(Ok(rf_models::terms::query::TermsResult::Terms(t))) => t,
        _ => Vec::new(),
    };
    if tags.is_empty() {
        return None;
    }
    let mut items = Vec::new();
    for t in tags {
        let link = if get_s(&a, "link") == "edit" {
            get_edit_term_link(ctx, &t, &t.taxonomy, &get_s(&a, "post_type")).unwrap_or_default()
        } else {
            get_term_link(ctx, &t)
        };
        items.push(TagCloudItem { term: t, link });
    }
    let ret = wp_generate_tag_cloud(ctx, &items, &Value::Object(a.clone()));
    let ret = apply_filters(ctx, "wp_tag_cloud", ret, &[Value::Object(a.clone())]);
    if get_s(&a, "format") != "array" && truthy(&get(&a, "echo")) {
        ctx.echo(&vs(&ret));
    }
    Some(ret)
}

/// `get_edit_term_link( $term, $taxonomy, $object_type )` (`None` = no link).
pub fn get_edit_term_link(
    ctx: &Ctx,
    term: &Term,
    taxonomy: &str,
    object_type: &str,
) -> Option<String> {
    let tax = rf_models::taxonomies::get_taxonomy(ctx, &term.taxonomy)?;
    if !rf_models::capabilities::current_user_can(ctx, "edit_term", &[json!(term.term_id)]) {
        return None;
    }
    let mut q = format!("taxonomy={taxonomy}&tag_ID={}", term.term_id);
    if !object_type.is_empty() {
        q.push_str(&format!("&post_type={object_type}"));
    } else if let Some(o) = tax.object_type.first() {
        q.push_str(&format!("&post_type={o}"));
    }
    let loc = if tax.show_ui {
        format!("{}?{q}", rf_core::links::admin_url(ctx, "term.php"))
    } else {
        String::new()
    };
    Some(apply_filters_str(
        ctx,
        "get_edit_term_link",
        loc,
        &[json!(term.term_id), json!(taxonomy), json!(object_type)],
    ))
}

fn num(v: &Value) -> (f64, bool) {
    match v {
        Value::Number(n) => (n.as_f64().unwrap_or(0.0), n.is_i64() || n.is_u64()),
        Value::String(s) => {
            let f = rf_core::php::floatval(s);
            (f, !s.contains(['.', 'e', 'E']))
        }
        Value::Bool(b) => (if *b { 1.0 } else { 0.0 }, true),
        _ => (0.0, true),
    }
}

/// `wp_generate_tag_cloud( $tags, $args )`: a string, or an array of links for
/// `format => array`. `topic_count_scale_callback` / `topic_count_text_callback` name
/// callables registered with [`crate::callables::register_callable`] (unknown names use
/// the defaults).
pub fn wp_generate_tag_cloud(ctx: &Ctx, tags: &[TagCloudItem], args: &Value) -> Value {
    let defaults = json!({
        "smallest": 8, "largest": 22, "unit": "pt", "number": 0, "format": "flat",
        "separator": "\n", "orderby": "name", "order": "ASC", "topic_count_text": null,
        "topic_count_text_callback": null, "topic_count_scale_callback": "default_topic_count_scale",
        "filter": 1, "show_count": 0,
    });
    let a = obj(&wp_parse_args(args, &defaults));
    let is_array = get_s(&a, "format") == "array";
    let empty_ret = if is_array { json!([]) } else { json!("") };
    if tags.is_empty() {
        return empty_ret;
    }
    // `None` = format the count with the `topic_count_text_callback` callable.
    let text_cb = crate::callables::lookup(ctx, a.get("topic_count_text_callback"));
    let nooped: Option<rf_l10n::NoopedPlural> =
        match a.get("topic_count_text").filter(|v| !v.is_null()) {
            Some(v) => Some(rf_l10n::NoopedPlural {
                singular: v
                    .get("singular")
                    .or_else(|| v.get(0))
                    .map(vs)
                    .unwrap_or_default(),
                plural: v
                    .get("plural")
                    .or_else(|| v.get(1))
                    .map(vs)
                    .unwrap_or_default(),
                context: v.get("context").filter(|x| !x.is_null()).map(vs),
                domain: v.get("domain").filter(|x| !x.is_null()).map(vs),
            }),
            None if !empty_key(&a, "topic_count_text_callback") => {
                if get_s(&a, "topic_count_text_callback") == "default_topic_count_text"
                    || text_cb.is_none()
                {
                    Some(rf_l10n::_n_noop("%s item", "%s items", None))
                } else {
                    None
                }
            }
            None if isset(&a, "single_text") && isset(&a, "multiple_text") => Some(
                rf_l10n::_n_noop(&get_s(&a, "single_text"), &get_s(&a, "multiple_text"), None),
            ),
            None => Some(rf_l10n::_n_noop("%s item", "%s items", None)),
        };
    let tv = Value::Array(tags.iter().map(item_to_value).collect());
    let sorted = apply_filters(
        ctx,
        "tag_cloud_sort",
        tv.clone(),
        &[Value::Object(a.clone())],
    );
    if empty(&sorted) {
        return empty_ret;
    }
    let mut tags: Vec<TagCloudItem> = if sorted != tv {
        arr(&sorted).iter().filter_map(item_from_value).collect()
    } else {
        let mut t = tags.to_vec();
        if get_s(&a, "order") == "RAND" {
            // PHP shuffle(): any random order; use a simple time-seeded permutation.
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(1) as usize;
            let n = t.len();
            for i in (1..n).rev() {
                let j = (seed.wrapping_mul(2654435761).wrapping_add(i * 40503)) % (i + 1);
                t.swap(i, j);
            }
        } else {
            if get_s(&a, "orderby") == "name" {
                t.sort_by(|x, y| strnatcasecmp(&x.term.name, &y.term.name));
            } else {
                t.sort_by_key(|x| x.term.count);
            }
            if get_s(&a, "order") == "DESC" {
                t.reverse();
            }
        }
        t
    };
    let number = value_intval(&get(&a, "number"));
    if number > 0 {
        tags.truncate(number as usize);
    }
    let scale_cb = crate::callables::lookup(ctx, a.get("topic_count_scale_callback"));
    let counts: Vec<i64> = tags
        .iter()
        .map(|t| match &scale_cb {
            Some(f) => value_intval(&f(ctx, &[json!(t.term.count)])),
            None => default_topic_count_scale(t.term.count),
        })
        .collect();
    let min = *counts.iter().min().unwrap_or(&0);
    let mut spread = counts.iter().max().unwrap_or(&0) - min;
    if spread <= 0 {
        spread = 1;
    }
    let (smallest, s_int) = num(&get(&a, "smallest"));
    let (largest, l_int) = num(&get(&a, "largest"));
    let mut font_spread = largest - smallest;
    let mut fs_int = s_int && l_int;
    if font_spread < 0.0 {
        font_spread = 1.0;
        fs_int = true;
    }
    let font_step = font_spread / spread as f64;
    let aria = truthy(&get(&a, "show_count")) || !(fs_int && font_spread == 0.0);
    let unit = get_s(&a, "unit");
    let mut data = Vec::new();
    for (key, t) in tags.iter().enumerate() {
        let real = t.term.count;
        let formatted = match (&nooped, &text_cb) {
            (Some(n), _) => crate::util::sprintf(
                &rf_l10n::translate_nooped_plural(ctx, n, real, "default"),
                &[&rf_l10n::number_format_i18n(ctx, real as f64, 0)],
            ),
            (None, Some(f)) => vs(&f(
                ctx,
                &[json!(real), item_to_value(t), Value::Object(a.clone())],
            )),
            (None, None) => String::new(),
        };
        let fsize = smallest + (counts[key] - min) as f64 * font_step;
        data.push(json!({
            "id": t.term.term_id,
            "url": t.link,
            "role": if t.link != "#" { "" } else { " role=\"button\"" },
            "name": t.term.name,
            "formatted_count": formatted,
            "slug": t.term.slug,
            "real_count": real,
            "class": format!("tag-cloud-link tag-link-{}", t.term.term_id),
            "font_size": float_to_string(fsize),
            "aria_label": if aria { format!(" aria-label=\"{} ({})\"", esc_attr(ctx, &t.term.name), esc_attr(ctx, &formatted)) } else { String::new() },
            "show_count": if truthy(&get(&a, "show_count")) { format!("<span class=\"tag-link-count\"> ({real})</span>") } else { String::new() },
        }));
    }
    let data = apply_filters(ctx, "wp_generate_tag_cloud_data", Value::Array(data), &[]);
    let mut links: Vec<String> = Vec::new();
    for (key, d) in arr(&data).iter().enumerate() {
        let class = format!(
            "{} tag-link-position-{}",
            d.get("class").map(vs).unwrap_or_default(),
            key + 1
        );
        let fs = d
            .get("font_size")
            .map(vs)
            .unwrap_or_default()
            .replace(',', ".");
        links.push(format!(
            "<a href=\"{}\"{} class=\"{}\" style=\"font-size: {};\"{}>{}{}</a>",
            esc_url(ctx, &d.get("url").map(vs).unwrap_or_default()),
            d.get("role").map(vs).unwrap_or_default(),
            esc_attr(ctx, &class),
            esc_attr(ctx, &format!("{fs}{unit}")),
            d.get("aria_label").map(vs).unwrap_or_default(),
            esc_html(ctx, &d.get("name").map(vs).unwrap_or_default()),
            d.get("show_count").map(vs).unwrap_or_default(),
        ));
    }
    let ret = match get_s(&a, "format").as_str() {
        "array" => json!(links),
        "list" => json!(format!(
            "<ul class='wp-tag-cloud' role='list'>\n\t<li>{}</li>\n</ul>\n",
            links.join("</li>\n\t<li>")
        )),
        _ => json!(links.join(&get_s(&a, "separator"))),
    };
    if truthy(&get(&a, "filter")) {
        let tv = Value::Array(tags.iter().map(item_to_value).collect());
        apply_filters(ctx, "wp_generate_tag_cloud", ret, &[tv, Value::Object(a)])
    } else {
        ret
    }
}
