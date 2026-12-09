//! The query-dependent part of wp-includes/general-template.php: the document title and
//! `wp_title()`, `single_*_title()`, archive titles / descriptions, `wp_get_archives()`,
//! `get_calendar()` (with its object cache), the date / time template tags,
//! `get_search_query()` and `paginate_links()`.
//!
//! `post: Option<&Post>` arguments mean "the global `$post`" when `None`. PHP functions
//! returning `false` / `null` return `None` here.

use crate::author_template::{get_the_author, get_the_author_meta};
use crate::bridge::theme;
use crate::category_template::term_description;
use crate::conditionals as c;
use crate::links::{
    get_day_link, get_month_link, get_pagenum_link, get_permalink, get_year_link, provider,
};
use crate::post_template::resolve_post;
use crate::query::QueriedObject;
use crate::state::{
    global_page, global_paged, registered_global, the_main_query, with_globals, with_globals_mut,
};
use crate::util::{arr, empty, get, get_s, sprintf, substr, vs};
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::options::{get_option_i64, get_option_str};
use rf_core::php::{intval, truthy, value_intval};
use rf_core::util::{add_query_arg, add_query_arg_values, md5_hex, wp_parse_args};
use rf_core::{Ctx, Map, Value, json};
use rf_formatting::escape::{esc_attr, esc_url};
use rf_formatting::phpfn::strip_tags;
use rf_l10n::{__, _x, DateTime, TimeZone, wp_locale};
use rf_models::Post;

fn pt_obj_value(ctx: &Ctx, name: &str) -> Value {
    rf_models::post_types::get_post_type_object(ctx, name)
        .map(|p| p.to_value())
        .unwrap_or(Value::Null)
}

/// The first `post_type` query var (`reset()` when it is an array).
fn query_post_type(ctx: &Ctx) -> String {
    let pt = c::get_query_var(ctx, "post_type", json!(""));
    match &pt {
        Value::Array(a) => a.first().map(vs).unwrap_or_default(),
        Value::Object(m) => m.values().next().map(vs).unwrap_or_default(),
        v => vs(v),
    }
}

/// `get_bloginfo( 'name' | 'description', 'display' )` for the title functions.
pub fn get_bloginfo_display(ctx: &Ctx, show: &str) -> String {
    rf_core::bloginfo::get_bloginfo(ctx, show, "display")
}

/// `get_search_query( $escaped )`.
pub fn get_search_query(ctx: &Ctx, escaped: bool) -> String {
    let q = vs(&apply_filters(
        ctx,
        "get_search_query",
        c::get_query_var(ctx, "s", json!("")),
        &[],
    ));
    if escaped { esc_attr(ctx, &q) } else { q }
}

/// `the_search_query()`.
pub fn the_search_query(ctx: &Ctx) {
    let q = apply_filters_str(ctx, "the_search_query", get_search_query(ctx, false), &[]);
    ctx.echo(&esc_attr(ctx, &q));
}

// ---------------------------------------------------------------------------------------
// Titles
// ---------------------------------------------------------------------------------------

/// `wp_get_document_title()`.
pub fn wp_get_document_title(ctx: &Ctx) -> String {
    let pre = apply_filters(ctx, "pre_get_document_title", json!(""), &[]);
    if !empty(&pre) {
        return vs(&pre);
    }
    let n = Value::Null;
    let mut title = Map::new();
    let t = if c::is_404(ctx) {
        __(ctx, "Page not found", "default")
    } else if c::is_search(ctx) {
        sprintf(
            &__(ctx, "Search Results for &#8220;%s&#8221;", "default"),
            &[&get_search_query(ctx, true)],
        )
    } else if c::is_front_page(ctx) {
        get_bloginfo_display(ctx, "name")
    } else if c::is_post_type_archive(ctx, &n) {
        post_type_archive_title(ctx, "", false).unwrap_or_default()
    } else if c::is_tax(ctx, &n, &n) {
        single_term_title(ctx, "", false).unwrap_or_default()
    } else if c::is_home(ctx) || c::is_singular(ctx, &n) {
        single_post_title(ctx, "", false).unwrap_or_default()
    } else if c::is_category(ctx, &n) || c::is_tag(ctx, &n) {
        single_term_title(ctx, "", false).unwrap_or_default()
    } else if c::is_author(ctx, &n)
        && let Some(o) = c::get_queried_object(ctx)
    {
        match o {
            QueriedObject::User(u) => u.display_name,
            _ => String::new(),
        }
    } else if c::is_year(ctx) {
        get_the_date(
            ctx,
            &_x(ctx, "Y", "yearly archives date format", "default"),
            None,
        )
        .unwrap_or_default()
    } else if c::is_month(ctx) {
        get_the_date(
            ctx,
            &_x(ctx, "F Y", "monthly archives date format", "default"),
            None,
        )
        .unwrap_or_default()
    } else if c::is_day(ctx) {
        get_the_date(ctx, "", None).unwrap_or_default()
    } else {
        String::new()
    };
    title.insert("title".into(), json!(t));
    let (paged, page) = (global_paged(ctx), global_page(ctx));
    if (paged >= 2 || page >= 2) && !c::is_404(ctx) {
        title.insert(
            "page".into(),
            json!(sprintf(
                &__(ctx, "Page %s", "default"),
                &[&paged.max(page).to_string()]
            )),
        );
    }
    if c::is_front_page(ctx) {
        title.insert(
            "tagline".into(),
            json!(get_bloginfo_display(ctx, "description")),
        );
    } else {
        title.insert("site".into(), json!(get_bloginfo_display(ctx, "name")));
    }
    let sep = apply_filters_str(ctx, "document_title_separator", "-", &[]);
    let title = apply_filters(ctx, "document_title_parts", Value::Object(title), &[]);
    let parts: Vec<String> = match &title {
        Value::Object(m) => m.values().filter(|v| truthy(v)).map(vs).collect(),
        Value::Array(a) => a.iter().filter(|v| truthy(v)).map(vs).collect(),
        _ => Vec::new(),
    };
    apply_filters_str(ctx, "document_title", parts.join(&format!(" {sep} ")), &[])
}

/// `_wp_render_title_tag()` (hooked to `wp_head` at priority 1).
pub fn wp_render_title_tag(ctx: &Ctx) {
    if !theme(ctx).current_theme_supports(ctx, "title-tag") {
        return;
    }
    ctx.echo(&format!("<title>{}</title>\n", wp_get_document_title(ctx)));
}

/// `wp_title( $sep, $display, $seplocation )` — returns the title (also echoed when
/// `display`).
pub fn wp_title(ctx: &Ctx, sep: &str, display: bool, seplocation: &str) -> String {
    let n = Value::Null;
    let m = c::get_query_var_str(ctx, "m");
    let year = c::get_query_var(ctx, "year", json!(""));
    let monthnum = c::get_query_var(ctx, "monthnum", json!(""));
    let day = c::get_query_var(ctx, "day", json!(""));
    let search = c::get_query_var_str(ctx, "s");
    const T_SEP: &str = "%WP_TITLE_SEP%";
    // `None` = a non-string title (null / int), which PHP resets to ''.
    let mut title: Option<String> = Some(String::new());
    let front = c::is_front_page(ctx);
    if c::is_single(ctx, &n) || (c::is_home(ctx) && !front) || (c::is_page(ctx, &n) && !front) {
        title = single_post_title(ctx, "", false);
    }
    let pta = c::is_post_type_archive(ctx, &n);
    let mut pt_has_archive = false;
    if pta {
        let pt = query_post_type(ctx);
        pt_has_archive = rf_models::post_types::get_post_type_object(ctx, &pt)
            .is_some_and(|o| truthy(&o.has_archive));
        if !pt_has_archive {
            title = post_type_archive_title(ctx, "", false);
        }
    }
    if c::is_category(ctx, &n) || c::is_tag(ctx, &n) {
        title = single_term_title(ctx, "", false);
    }
    if c::is_tax(ctx, &n, &n)
        && let Some(QueriedObject::Term(t)) = c::get_queried_object(ctx)
    {
        let label = rf_models::taxonomies::get_taxonomy(ctx, &t.taxonomy)
            .and_then(|x| x.labels.get("name").cloned())
            .unwrap_or_default();
        title = single_term_title(ctx, &format!("{label}{T_SEP}"), false);
    }
    if c::is_author(ctx, &n)
        && !pta
        && let Some(QueriedObject::User(u)) = c::get_queried_object(ctx)
    {
        title = Some(u.display_name);
    }
    if pta && pt_has_archive {
        title = post_type_archive_title(ctx, "", false);
    }
    let loc = wp_locale(ctx);
    let archive = c::is_archive(ctx);
    if archive && !empty(&json!(m)) {
        let my_year = substr(&m, 0, Some(4));
        let my_month = substr(&m, 4, Some(2));
        let my_day = intval(&substr(&m, 6, Some(2)));
        let mut t = my_year;
        if truthy(&json!(my_month)) {
            t.push_str(&format!("{T_SEP}{}", loc.get_month(&my_month)));
        }
        if my_day != 0 {
            t.push_str(&format!("{T_SEP}{my_day}"));
        }
        title = Some(t);
    }
    if archive && !empty(&year) {
        let mut t = if year.is_string() {
            Some(vs(&year))
        } else {
            None
        };
        if !empty(&monthnum) {
            t = Some(format!(
                "{}{T_SEP}{}",
                vs(&year),
                loc.get_month(vs(&monthnum))
            ));
        }
        if !empty(&day) {
            t = Some(format!(
                "{}{T_SEP}{}",
                t.clone().unwrap_or_else(|| vs(&year)),
                rf_l10n::zeroise(vs(&day), 2)
            ));
        }
        title = t;
    }
    if c::is_search(ctx) {
        title = Some(sprintf(
            &__(ctx, "Search Results %1$s %2$s", "default"),
            &[T_SEP, &strip_tags(&search)],
        ));
    }
    if c::is_404(ctx) {
        title = Some(__(ctx, "Page not found", "default"));
    }
    let title = title.unwrap_or_default();
    let mut prefix = String::new();
    let mut parts: Vec<Value> = Vec::new();
    if !title.is_empty() {
        prefix = format!(" {sep} ");
        parts = title.split(T_SEP).map(|s| json!(s)).collect();
    }
    let parts = apply_filters(ctx, "wp_title_parts", Value::Array(parts), &[]);
    let mut parts: Vec<String> = arr(&parts).iter().map(vs).collect();
    let joiner = format!(" {sep} ");
    let out = if seplocation == "right" {
        parts.reverse();
        format!("{}{prefix}", parts.join(&joiner))
    } else {
        format!("{prefix}{}", parts.join(&joiner))
    };
    let out = apply_filters_str(ctx, "wp_title", out, &[json!(sep), json!(seplocation)]);
    if display {
        ctx.echo(&out);
    }
    out
}

fn emit(ctx: &Ctx, s: String, display: bool) -> Option<String> {
    if display {
        ctx.echo(&s);
    }
    Some(s)
}

/// `single_post_title( $prefix, $display )` (returns the title also when displaying).
pub fn single_post_title(ctx: &Ctx, prefix: &str, display: bool) -> Option<String> {
    let Some(QueriedObject::Post(p)) = c::get_queried_object(ctx) else {
        return None;
    };
    let t = apply_filters_str(
        ctx,
        "single_post_title",
        p.post_title.clone(),
        &[p.to_value()],
    );
    emit(ctx, format!("{prefix}{t}"), display)
}

/// `post_type_archive_title( $prefix, $display )`.
pub fn post_type_archive_title(ctx: &Ctx, prefix: &str, display: bool) -> Option<String> {
    if !c::is_post_type_archive(ctx, &Value::Null) {
        return None;
    }
    let pt = query_post_type(ctx);
    let name = rf_models::post_types::get_post_type_object(ctx, &pt)
        .and_then(|o| o.labels.get("name").cloned())
        .unwrap_or_default();
    let t = apply_filters_str(ctx, "post_type_archive_title", name, &[json!(pt)]);
    emit(ctx, format!("{prefix}{t}"), display)
}

/// `single_cat_title( $prefix, $display )`.
pub fn single_cat_title(ctx: &Ctx, prefix: &str, display: bool) -> Option<String> {
    single_term_title(ctx, prefix, display)
}

/// `single_tag_title( $prefix, $display )`.
pub fn single_tag_title(ctx: &Ctx, prefix: &str, display: bool) -> Option<String> {
    single_term_title(ctx, prefix, display)
}

/// `single_term_title( $prefix, $display )`.
pub fn single_term_title(ctx: &Ctx, prefix: &str, display: bool) -> Option<String> {
    let o = c::get_queried_object(ctx)?;
    let n = Value::Null;
    let name = match &o {
        QueriedObject::Term(t) => t.name.clone(),
        _ => String::new(),
    };
    let tn = if c::is_category(ctx, &n) {
        apply_filters_str(ctx, "single_cat_title", name, &[])
    } else if c::is_tag(ctx, &n) {
        apply_filters_str(ctx, "single_tag_title", name, &[])
    } else if c::is_tax(ctx, &n, &n) {
        apply_filters_str(ctx, "single_term_title", name, &[])
    } else {
        return None;
    };
    if empty(&json!(tn)) {
        return None;
    }
    emit(ctx, format!("{prefix}{tn}"), display)
}

/// `single_month_title( $prefix, $display )`.
pub fn single_month_title(ctx: &Ctx, prefix: &str, display: bool) -> Option<String> {
    let m = c::get_query_var_str(ctx, "m");
    let year = c::get_query_var(ctx, "year", json!(""));
    let monthnum = c::get_query_var(ctx, "monthnum", json!(""));
    let loc = wp_locale(ctx);
    let (my_year, my_month) = if !empty(&monthnum) && !empty(&year) {
        (vs(&year), loc.get_month(vs(&monthnum)).to_string())
    } else if !empty(&json!(m)) {
        (
            substr(&m, 0, Some(4)),
            loc.get_month(substr(&m, 4, Some(2))).to_string(),
        )
    } else {
        (String::new(), String::new())
    };
    if empty(&json!(my_month)) {
        return None;
    }
    emit(ctx, format!("{prefix}{my_month}{prefix}{my_year}"), display)
}

/// `the_archive_title( $before, $after )`.
pub fn the_archive_title(ctx: &Ctx, before: &str, after: &str) {
    let t = get_the_archive_title(ctx);
    if !empty(&json!(t)) {
        ctx.echo(&format!("{before}{t}{after}"));
    }
}

/// `get_the_archive_title()`.
pub fn get_the_archive_title(ctx: &Ctx) -> String {
    let n = Value::Null;
    let mut title = __(ctx, "Archives", "default");
    let mut prefix = String::new();
    let x = |t: &str, cx: &str| _x(ctx, t, cx, "default");
    if c::is_category(ctx, &n) {
        title = single_cat_title(ctx, "", false).unwrap_or_default();
        prefix = x("Category:", "category archive title prefix");
    } else if c::is_tag(ctx, &n) {
        title = single_tag_title(ctx, "", false).unwrap_or_default();
        prefix = x("Tag:", "tag archive title prefix");
    } else if c::is_author(ctx, &n) {
        title = get_the_author(ctx);
        prefix = x("Author:", "author archive title prefix");
    } else if c::is_year(ctx) {
        title = get_the_date(ctx, &x("Y", "yearly archives date format"), None).unwrap_or_default();
        prefix = x("Year:", "date archive title prefix");
    } else if c::is_month(ctx) {
        title =
            get_the_date(ctx, &x("F Y", "monthly archives date format"), None).unwrap_or_default();
        prefix = x("Month:", "date archive title prefix");
    } else if c::is_day(ctx) {
        title =
            get_the_date(ctx, &x("F j, Y", "daily archives date format"), None).unwrap_or_default();
        prefix = x("Day:", "date archive title prefix");
    } else if c::is_tax(ctx, &json!("post_format"), &n) {
        for (slug, label) in [
            ("aside", "Asides"),
            ("gallery", "Galleries"),
            ("image", "Images"),
            ("video", "Videos"),
            ("quote", "Quotes"),
            ("link", "Links"),
            ("status", "Statuses"),
            ("audio", "Audio"),
            ("chat", "Chats"),
        ] {
            if c::is_tax(
                ctx,
                &json!("post_format"),
                &json!(format!("post-format-{slug}")),
            ) {
                title = x(label, "post format archive title");
                break;
            }
        }
    } else if c::is_post_type_archive(ctx, &n) {
        title = post_type_archive_title(ctx, "", false).unwrap_or_default();
        prefix = x("Archives:", "post type archive title prefix");
    } else if c::is_tax(ctx, &n, &n)
        && let Some(QueriedObject::Term(t)) = c::get_queried_object(ctx)
    {
        let singular = rf_models::taxonomies::get_taxonomy(ctx, &t.taxonomy)
            .and_then(|x| x.labels.get("singular_name").cloned())
            .unwrap_or_default();
        title = single_term_title(ctx, "", false).unwrap_or_default();
        prefix = sprintf(
            &x("%s:", "taxonomy term archive title prefix"),
            &[&singular],
        );
    }
    let original = title.clone();
    let prefix = apply_filters_str(ctx, "get_the_archive_title_prefix", prefix, &[]);
    if truthy(&json!(prefix)) {
        title = sprintf(
            &x("%1$s %2$s", "archive title"),
            &[&prefix, &format!("<span>{title}</span>")],
        );
    }
    apply_filters_str(
        ctx,
        "get_the_archive_title",
        title,
        &[json!(original), json!(prefix)],
    )
}

/// `the_archive_description( $before, $after )`.
pub fn the_archive_description(ctx: &Ctx, before: &str, after: &str) {
    let d = get_the_archive_description(ctx);
    if truthy(&json!(d)) {
        ctx.echo(&format!("{before}{d}{after}"));
    }
}

/// `get_the_archive_description()`.
pub fn get_the_archive_description(ctx: &Ctx) -> String {
    let d = if c::is_author(ctx, &Value::Null) {
        get_the_author_meta(ctx, "description", 0)
    } else if c::is_post_type_archive(ctx, &Value::Null) {
        get_the_post_type_description(ctx)
    } else {
        term_description(ctx, 0)
    };
    apply_filters_str(ctx, "get_the_archive_description", d, &[])
}

/// `get_the_post_type_description()`.
pub fn get_the_post_type_description(ctx: &Ctx) -> String {
    let pt = query_post_type(ctx);
    let d = rf_models::post_types::get_post_type_object(ctx, &pt)
        .map(|o| o.description.clone())
        .unwrap_or_default();
    apply_filters_str(
        ctx,
        "get_the_post_type_description",
        d,
        &[pt_obj_value(ctx, &pt)],
    )
}

// ---------------------------------------------------------------------------------------
// Archives
// ---------------------------------------------------------------------------------------

/// `get_archives_link( $url, $text, $format, $before, $after, $selected )`.
pub fn get_archives_link(
    ctx: &Ctx,
    url: &str,
    text: &str,
    format: &str,
    before: &str,
    after: &str,
    selected: bool,
) -> String {
    let text = rf_formatting::texturize::wptexturize(ctx, text);
    let url = esc_url(ctx, url);
    let aria = if selected {
        " aria-current=\"page\""
    } else {
        ""
    };
    let html = match format {
        "link" => format!(
            "\t<link rel='archives' title='{}' href='{url}' />\n",
            esc_attr(ctx, &text)
        ),
        "option" => {
            let sel = if selected { " selected='selected'" } else { "" };
            format!("\t<option value='{url}'{sel}>{before} {text} {after}</option>\n")
        }
        "html" => format!("\t<li>{before}<a href='{url}'{aria}>{text}</a>{after}</li>\n"),
        _ => format!("\t{before}<a href='{url}'{aria}>{text}</a>{after}\n"),
    };
    apply_filters_str(
        ctx,
        "get_archives_link",
        html,
        &[
            json!(url),
            json!(text),
            json!(format),
            json!(before),
            json!(after),
            json!(selected),
        ],
    )
}

fn archive_rows(ctx: &Ctx, query: &str, last_changed: &str) -> Vec<Map<String, Value>> {
    let key = format!("wp_get_archives:{}", md5_hex(query.as_bytes()));
    let salt = [last_changed.to_string()];
    if let Some(Value::Array(a)) =
        rf_models::users::util::wp_cache_get_salted(ctx, &key, "post-queries", &salt)
        && !a.is_empty()
    {
        return a.iter().filter_map(|v| v.as_object().cloned()).collect();
    }
    let rows: Vec<Map<String, Value>> = ctx
        .db()
        .get_results(query, ())
        .unwrap_or_default()
        .into_iter()
        .map(|r| {
            r.0.into_iter()
                .map(|(k, v)| (k, v.map(Value::String).unwrap_or(Value::Null)))
                .collect()
        })
        .collect();
    rf_models::users::util::wp_cache_set_salted(ctx, &key, json!(rows), "post-queries", &salt);
    rows
}

/// `wp_get_archives( $args )`: `None` = the post type is not viewable. The markup is
/// echoed when `echo` is truthy and returned in every case.
pub fn wp_get_archives(ctx: &Ctx, args: &Value) -> Option<String> {
    let defaults = json!({
        "type": "monthly", "limit": "", "format": "html", "before": "", "after": "",
        "show_post_count": false, "echo": 1, "order": "DESC", "post_type": "post",
        "year": c::get_query_var(ctx, "year", json!("")),
        "monthnum": c::get_query_var(ctx, "monthnum", json!("")),
        "day": c::get_query_var(ctx, "day", json!("")),
        "w": c::get_query_var(ctx, "w", json!("")),
    });
    let args = apply_filters(ctx, "wp_get_archives_args", args.clone(), &[]);
    let mut pa = wp_parse_args(&args, &defaults)
        .as_object()
        .cloned()
        .unwrap_or_default();
    let pt_name = get_s(&pa, "post_type");
    let pto = rf_models::post_types::get_post_type_object(ctx, &pt_name)?;
    if !rf_models::post_types::is_post_type_viewable(ctx, &pto.name) {
        return None;
    }
    let post_type = pto.name.clone();
    pa.insert("post_type".into(), json!(post_type));
    if get_s(&pa, "type").is_empty() {
        pa.insert("type".into(), json!("monthly"));
    }
    let limit = if !empty(&get(&pa, "limit")) {
        format!(" LIMIT {}", rf_core::php::absint(&get(&pa, "limit")))
    } else {
        String::new()
    };
    let order = if get_s(&pa, "order").to_uppercase() == "ASC" {
        "ASC"
    } else {
        "DESC"
    };
    let sql_where = format!(
        "WHERE post_type = {} AND post_status = 'publish'",
        crate::util::q(&post_type)
    );
    let pav = Value::Object(pa.clone());
    let where_ = apply_filters_str(
        ctx,
        "getarchives_where",
        sql_where,
        std::slice::from_ref(&pav),
    );
    let join = apply_filters_str(ctx, "getarchives_join", "", &[pav]);
    let posts = ctx.db().posts();
    let last_changed = rf_models::users::util::wp_cache_get_last_changed(ctx, "posts");
    let typ = get_s(&pa, "type");
    let fmt = get_s(&pa, "format");
    let before = get_s(&pa, "before");
    let after0 = get_s(&pa, "after");
    let show_count = truthy(&get(&pa, "show_post_count"));
    let archive = c::is_archive(ctx);
    let (qy, qm, qd, qw) = (
        get_s(&pa, "year"),
        get_s(&pa, "monthnum"),
        get_s(&pa, "day"),
        get_s(&pa, "w"),
    );
    let s = |r: &Map<String, Value>, k: &str| r.get(k).map(vs).unwrap_or_default();
    let with_pt = |url: String| {
        if post_type != "post" {
            add_query_arg(&[("post_type", Some(&post_type))], &url)
        } else {
            url
        }
    };
    let mut after = after0.clone();
    let mut output = String::new();
    let loc = wp_locale(ctx);
    match typ.as_str() {
        "monthly" => {
            let query = format!(
                "SELECT YEAR(post_date) AS `year`, MONTH(post_date) AS `month`, count(ID) as posts FROM {posts} {join} {where_} GROUP BY YEAR(post_date), MONTH(post_date) ORDER BY post_date {order} {limit}"
            );
            for r in archive_rows(ctx, &query, &last_changed) {
                let (y, m) = (s(&r, "year"), s(&r, "month"));
                let url = with_pt(get_month_link(ctx, intval(&y), intval(&m)));
                let text = sprintf(&__(ctx, "%1$s %2$d", "default"), &[loc.get_month(&m), &y]);
                if show_count {
                    after = format!("&nbsp;({}){after0}", s(&r, "posts"));
                }
                let selected = archive && qy == y && qm == m;
                output.push_str(&get_archives_link(
                    ctx, &url, &text, &fmt, &before, &after, selected,
                ));
            }
        }
        "yearly" => {
            let query = format!(
                "SELECT YEAR(post_date) AS `year`, count(ID) as posts FROM {posts} {join} {where_} GROUP BY YEAR(post_date) ORDER BY post_date {order} {limit}"
            );
            for r in archive_rows(ctx, &query, &last_changed) {
                let y = s(&r, "year");
                let url = with_pt(get_year_link(ctx, intval(&y)));
                let text = intval(&y).to_string();
                if show_count {
                    after = format!("&nbsp;({}){after0}", s(&r, "posts"));
                }
                let selected = archive && qy == y;
                output.push_str(&get_archives_link(
                    ctx, &url, &text, &fmt, &before, &after, selected,
                ));
            }
        }
        "daily" => {
            let query = format!(
                "SELECT YEAR(post_date) AS `year`, MONTH(post_date) AS `month`, DAYOFMONTH(post_date) AS `dayofmonth`, count(ID) as posts FROM {posts} {join} {where_} GROUP BY YEAR(post_date), MONTH(post_date), DAYOFMONTH(post_date) ORDER BY post_date {order} {limit}"
            );
            for r in archive_rows(ctx, &query, &last_changed) {
                let (y, m, d) = (s(&r, "year"), s(&r, "month"), s(&r, "dayofmonth"));
                let url = with_pt(get_day_link(ctx, intval(&y), intval(&m), intval(&d)));
                let date = format!(
                    "{}-{:02}-{:02} 00:00:00",
                    intval(&y),
                    intval(&m),
                    intval(&d)
                );
                let text =
                    rf_l10n::mysql2date(ctx, &get_option_str(ctx, "date_format"), &date, true)
                        .unwrap_or_default();
                if show_count {
                    after = format!("&nbsp;({}){after0}", s(&r, "posts"));
                }
                let selected = archive && qy == y && qm == m && qd == d;
                output.push_str(&get_archives_link(
                    ctx, &url, &text, &fmt, &before, &after, selected,
                ));
            }
        }
        "weekly" => {
            let week = rf_models::users::date_query::wp_mysql_week(ctx, "`post_date`");
            let query = format!(
                "SELECT DISTINCT {week} AS `week`, YEAR( `post_date` ) AS `yr`, DATE_FORMAT( `post_date`, '%Y-%m-%d' ) AS `yyyymmdd`, count( `ID` ) AS `posts` FROM `{posts}` {join} {where_} GROUP BY {week}, YEAR( `post_date` ) ORDER BY `post_date` {order} {limit}"
            );
            let mut last = String::new();
            let df = get_option_str(ctx, "date_format");
            for r in archive_rows(ctx, &query, &last_changed) {
                let w = s(&r, "week");
                if w == last {
                    continue;
                }
                let yr = s(&r, "yr");
                last = w.clone();
                let wk = rf_l10n::get_weekstartend(
                    ctx,
                    &s(&r, "yyyymmdd"),
                    Some(get_option_i64(ctx, "start_of_week")),
                );
                let start = rf_l10n::date_i18n(ctx, &df, Some(wk.start), false);
                let end = rf_l10n::date_i18n(ctx, &df, Some(wk.end), false);
                let url = with_pt(add_query_arg(
                    &[("m", Some(&yr)), ("w", Some(&w))],
                    &rf_core::links::home_url(ctx, "/"),
                ));
                let text = format!("{start}&#8211;{end}");
                if show_count {
                    after = format!("&nbsp;({}){after0}", s(&r, "posts"));
                }
                let selected = archive && qy == yr && qw == w;
                output.push_str(&get_archives_link(
                    ctx, &url, &text, &fmt, &before, &after, selected,
                ));
            }
        }
        "postbypost" | "alpha" => {
            let orderby = if typ == "alpha" {
                "post_title ASC "
            } else {
                "post_date DESC, ID DESC "
            };
            let query = format!("SELECT * FROM {posts} {join} {where_} ORDER BY {orderby} {limit}");
            for r in archive_rows(ctx, &query, &last_changed) {
                if s(&r, "post_date") == "0000-00-00 00:00:00" {
                    continue;
                }
                let row = rf_core::DbRow(
                    r.iter()
                        .map(|(k, v)| (k.clone(), if v.is_null() { None } else { Some(vs(v)) }))
                        .collect(),
                );
                let p = Post::from_row(&row);
                let url = get_permalink(ctx, &p);
                let text = if truthy(&json!(p.post_title)) {
                    strip_tags(&apply_filters_str(
                        ctx,
                        "the_title",
                        p.post_title.clone(),
                        &[json!(s(&r, "ID"))],
                    ))
                } else {
                    p.id.to_string()
                };
                let selected = crate::post_template::get_the_id(ctx) == Some(p.id);
                output.push_str(&get_archives_link(
                    ctx, &url, &text, &fmt, &before, &after, selected,
                ));
            }
        }
        _ => {}
    }
    if truthy(&get(&pa, "echo")) {
        ctx.echo(&output);
    }
    Some(output)
}

// ---------------------------------------------------------------------------------------
// Calendar
// ---------------------------------------------------------------------------------------

/// `calendar_week_mod( $num )`.
pub fn calendar_week_mod(num: i64) -> i64 {
    num - 7 * num.div_euclid(7)
}

fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            Value::Object(
                keys.into_iter()
                    .map(|k| (k.clone(), sorted(&m[k])))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        v => v.clone(),
    }
}

/// `gmdate( 'w', mktime( 0, 0, 0, $month, $day, $year ) )`.
fn weekday(year: i64, month: i64, day: i64) -> i64 {
    (rf_l10n::mktime(0, 0, 0, month, day, year).div_euclid(86400) + 4).rem_euclid(7)
}

/// `get_calendar( $args )` (`initial`, `display`, `post_type`): `None` = no published
/// posts of the type (PHP returns nothing). The markup is echoed when `display` is truthy
/// and returned in every case. Results are cached in the `calendar` object cache group
/// (cleared by [`delete_get_calendar_cache`]).
pub fn get_calendar(ctx: &Ctx, args: &Value) -> Option<String> {
    let defaults = json!({"initial": true, "display": true, "post_type": "post"});
    let args = match args {
        Value::Object(_) => args.clone(),
        _ => json!({}),
    };
    let mut a = apply_filters(
        ctx,
        "get_calendar_args",
        wp_parse_args(&args, &defaults),
        &[],
    )
    .as_object()
    .cloned()
    .unwrap_or_default();
    if !rf_models::post_types::post_type_exists(ctx, &get_s(&a, "post_type")) {
        a.insert("post_type".into(), json!("post"));
    }
    let w = ctx.req.get.get("w").map(value_intval).unwrap_or(0);
    let (m, monthnum, year) = (
        registered_global(ctx, "m"),
        registered_global(ctx, "monthnum"),
        registered_global(ctx, "year"),
    );
    let mut ca = a.clone();
    ca.shift_remove("display");
    ca.insert(
        "globals".into(),
        json!({"m": m, "monthnum": monthnum, "year": year, "week": w}),
    );
    let key = md5_hex(
        serde_json::to_string(&sorted(&Value::Object(ca)))
            .unwrap_or_default()
            .as_bytes(),
    );
    let display = truthy(&get(&a, "display"));
    let av = Value::Object(a.clone());
    let cache = ctx.cache.borrow_mut().get("get_calendar", "calendar");
    if let Some(Value::Object(cm)) = &cache
        && let Some(hit) = cm.get(&key)
    {
        let out = apply_filters_str(ctx, "get_calendar", vs(hit), &[av]);
        return emit(ctx, out, display);
    }
    let mut cache = match cache {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    let post_type = get_s(&a, "post_type");
    let posts = ctx.db().posts();
    let ptq = crate::util::q(&post_type);
    if the_main_query(ctx).data().posts.is_empty() {
        let got = ctx
            .db()
            .get_var(&format!("SELECT 1 as test\n\t\t\t\tFROM {posts}\n\t\t\t\tWHERE post_type = {ptq}\n\t\t\t\tAND post_status = 'publish'\n\t\t\t\tLIMIT 1"), ())
            .ok()
            .flatten();
        if !truthy(&json!(got.unwrap_or_default())) {
            cache.insert(key, json!(""));
            ctx.cache
                .borrow_mut()
                .set("get_calendar", Value::Object(cache), "calendar");
            return None;
        }
    }
    let week_begins = get_option_i64(ctx, "start_of_week");
    let (thisyear, thismonth) = if !empty(&monthnum) && !empty(&year) {
        (value_intval(&year), value_intval(&monthnum))
    } else if w != 0 {
        let y = intval(&substr(&vs(&m), 0, Some(4)));
        let d = (w - 1) * 7 + 6;
        let mo = ctx
            .db()
            .get_var(
                &format!("SELECT DATE_FORMAT((DATE_ADD('{y}0101', INTERVAL {d} DAY) ), '%m')"),
                (),
            )
            .ok()
            .flatten()
            .unwrap_or_default();
        (y, intval(&mo))
    } else if !empty(&m) {
        let ms = vs(&m);
        let y = intval(&substr(&ms, 0, Some(4)));
        (
            y,
            if ms.len() < 6 {
                1
            } else {
                intval(&substr(&ms, 4, Some(2)))
            },
        )
    } else {
        (
            intval(&rf_l10n::current_time(ctx, "Y", false)),
            intval(&rf_l10n::current_time(ctx, "m", false)),
        )
    };
    let unixmonth = rf_l10n::mktime(0, 0, 0, thismonth, 1, thisyear);
    let gm = |f: &str, ts: i64| DateTime::from_timestamp(ts, TimeZone::utc()).format(f);
    let last_day = gm("t", unixmonth);
    let tm = rf_l10n::zeroise(thismonth, 2);
    let tmd = intval(&tm);
    let prev = ctx
        .db()
        .get_row(
            &format!("SELECT MONTH(post_date) AS month, YEAR(post_date) AS year\n\t\t\tFROM {posts}\n\t\t\tWHERE post_date < '{thisyear}-{tmd}-01'\n\t\t\tAND post_type = {ptq} AND post_status = 'publish'\n\t\t\tORDER BY post_date DESC\n\t\t\tLIMIT 1"),
            (),
        )
        .ok()
        .flatten();
    let next = ctx
        .db()
        .get_row(
            &format!("SELECT MONTH(post_date) AS month, YEAR(post_date) AS year\n\t\t\tFROM {posts}\n\t\t\tWHERE post_date > '{thisyear}-{tmd}-{} 23:59:59'\n\t\t\tAND post_type = {ptq} AND post_status = 'publish'\n\t\t\tORDER BY post_date ASC\n\t\t\tLIMIT 1", intval(&last_day)),
            (),
        )
        .ok()
        .flatten();
    let loc = wp_locale(ctx);
    let caption = _x(ctx, "%1$s %2$s", "calendar caption", "default");
    let mut out = format!(
        "<table id=\"wp-calendar\" class=\"wp-calendar-table\">\n\t<caption>{}</caption>\n\t<thead>\n\t<tr>",
        sprintf(&caption, &[loc.get_month(thismonth), &gm("Y", unixmonth)])
    );
    let initial = truthy(&get(&a, "initial"));
    for wdcount in 0..=6 {
        let wd = loc
            .get_weekday(((wdcount + week_begins).rem_euclid(7)) as usize)
            .to_string();
        let day_name = if initial {
            loc.get_weekday_initial(&wd)
        } else {
            loc.get_weekday_abbrev(&wd)
        };
        out.push_str(&format!(
            "\n\t\t<th scope=\"col\" aria-label=\"{}\">{day_name}</th>",
            esc_attr(ctx, &wd)
        ));
    }
    out.push_str("\n\t</tr>\n\t</thead>\n\t<tbody>\n\t<tr>");
    let days_sql = format!(
        "SELECT DISTINCT DAYOFMONTH(post_date)\n\t\t\tFROM {posts} WHERE post_date >= '{thisyear}-{tmd}-01 00:00:00'\n\t\t\tAND post_type = {ptq} AND post_status = 'publish'\n\t\t\tAND post_date <= '{thisyear}-{tmd}-{} 23:59:59'",
        intval(&last_day)
    );
    let daywithpost: Vec<i64> = ctx
        .db()
        .get_col(&days_sql, ())
        .unwrap_or_default()
        .iter()
        .map(|s| intval(s))
        .collect();
    let pad = calendar_week_mod(intval(&gm("w", unixmonth)) - week_begins);
    if pad > 0 {
        out.push_str(&format!(
            "\n\t\t<td colspan=\"{pad}\" class=\"pad\">&nbsp;</td>"
        ));
    }
    let mut newrow = false;
    let daysinmonth = intval(&gm("t", unixmonth));
    let (cj, cm, cy) = (
        intval(&rf_l10n::current_time(ctx, "j", false)),
        intval(&rf_l10n::current_time(ctx, "m", false)),
        intval(&rf_l10n::current_time(ctx, "Y", false)),
    );
    let daily_fmt = _x(ctx, "F j, Y", "daily archives date format", "default");
    let mut day = 1;
    while day <= daysinmonth {
        if newrow {
            out.push_str("\n\t</tr>\n\t<tr>\n\t\t");
        }
        newrow = false;
        if cj == day && cm == thismonth && cy == thisyear {
            out.push_str("<td id=\"today\">");
        } else {
            out.push_str("<td>");
        }
        if daywithpost.contains(&day) {
            let ts = rf_l10n::strtotime(&format!("{thisyear}-{thismonth}-{day}"), ctx.time())
                .unwrap_or(0);
            let label = sprintf(
                &__(ctx, "Posts published on %s", "default"),
                &[&gm(&daily_fmt, ts)],
            );
            out.push_str(&format!(
                "<a href=\"{}\" aria-label=\"{}\">{day}</a>",
                get_day_link(ctx, thisyear, thismonth, day),
                esc_attr(ctx, &label)
            ));
        } else {
            out.push_str(&day.to_string());
        }
        out.push_str("</td>");
        if calendar_week_mod(weekday(thisyear, thismonth, day) - week_begins) == 6 {
            newrow = true;
        }
        day += 1;
    }
    let pad = 7 - calendar_week_mod(weekday(thisyear, thismonth, day) - week_begins);
    if 0 < pad && pad < 7 {
        out.push_str(&format!(
            "\n\t\t<td class=\"pad\" colspan=\"{pad}\">&nbsp;</td>"
        ));
    }
    out.push_str("\n\t</tr>\n\t</tbody>");
    out.push_str("\n\t</table>");
    out.push_str(&format!(
        "<nav aria-label=\"{}\" class=\"wp-calendar-nav\">",
        __(ctx, "Previous and next months", "default")
    ));
    match prev {
        Some(p) => out.push_str(&format!(
            "\n\t\t<span class=\"wp-calendar-nav-prev\"><a href=\"{}\">&laquo; {}</a></span>",
            get_month_link(ctx, intval(p.s("year")), intval(p.s("month"))),
            loc.get_month_abbrev(loc.get_month(p.s("month")))
        )),
        None => out.push_str("\n\t\t<span class=\"wp-calendar-nav-prev\">&nbsp;</span>"),
    }
    out.push_str("\n\t\t<span class=\"pad\">&nbsp;</span>");
    match next {
        Some(n) => out.push_str(&format!(
            "\n\t\t<span class=\"wp-calendar-nav-next\"><a href=\"{}\">{} &raquo;</a></span>",
            get_month_link(ctx, intval(n.s("year")), intval(n.s("month"))),
            loc.get_month_abbrev(loc.get_month(n.s("month")))
        )),
        None => out.push_str("\n\t\t<span class=\"wp-calendar-nav-next\">&nbsp;</span>"),
    }
    out.push_str("\n\t</nav>");
    cache.insert(key, json!(out));
    ctx.cache
        .borrow_mut()
        .set("get_calendar", Value::Object(cache), "calendar");
    let out = apply_filters_str(ctx, "get_calendar", out, &[av]);
    emit(ctx, out, display)
}

/// `delete_get_calendar_cache()`.
pub fn delete_get_calendar_cache(ctx: &Ctx) {
    ctx.cache.borrow_mut().delete("get_calendar", "calendar");
}

// ---------------------------------------------------------------------------------------
// Date / time tags
// ---------------------------------------------------------------------------------------

/// `is_new_day()`.
pub fn is_new_day(ctx: &Ctx) -> bool {
    with_globals(ctx, |g| g.currentday != g.previousday)
}

/// `the_date_xml()`.
pub fn the_date_xml(ctx: &Ctx) {
    if let Some(p) = resolve_post(ctx, None) {
        ctx.echo(&rf_l10n::mysql2date(ctx, "Y-m-d", &p.post_date, false).unwrap_or_default());
    }
}

/// `the_date( $format, $before, $after, $display )` (returns the value also when
/// displaying).
pub fn the_date(ctx: &Ctx, format: &str, before: &str, after: &str, display: bool) -> String {
    let mut d = String::new();
    if is_new_day(ctx) {
        d = format!(
            "{before}{}{after}",
            get_the_date(ctx, format, None).unwrap_or_default()
        );
        with_globals_mut(ctx, |g| g.previousday = g.currentday.clone());
    }
    let d = apply_filters_str(
        ctx,
        "the_date",
        d,
        &[json!(format), json!(before), json!(after)],
    );
    if display {
        ctx.echo(&d);
    }
    d
}

fn post_arg(p: &Option<Post>) -> Value {
    p.as_ref().map(|p| p.to_value()).unwrap_or(Value::Null)
}

/// `get_the_date( $format, $post )`.
pub fn get_the_date(ctx: &Ctx, format: &str, post: Option<&Post>) -> Option<String> {
    let post = resolve_post(ctx, post)?;
    let f = if format.is_empty() {
        get_option_str(ctx, "date_format")
    } else {
        format.to_string()
    };
    let d = get_post_time(ctx, &f, false, Some(&post), true)
        .map(Value::String)
        .unwrap_or(Value::Bool(false));
    Some(vs(&apply_filters(
        ctx,
        "get_the_date",
        d,
        &[json!(format), post.to_value()],
    )))
}

/// `the_modified_date( $format, $before, $after, $display )`.
pub fn the_modified_date(
    ctx: &Ctx,
    format: &str,
    before: &str,
    after: &str,
    display: bool,
) -> String {
    let d = format!(
        "{before}{}{after}",
        get_the_modified_date(ctx, format, None).unwrap_or_default()
    );
    let d = apply_filters_str(
        ctx,
        "the_modified_date",
        d,
        &[json!(format), json!(before), json!(after)],
    );
    if display {
        ctx.echo(&d);
    }
    d
}

/// `get_the_modified_date( $format, $post )` (filtered even without a post).
pub fn get_the_modified_date(ctx: &Ctx, format: &str, post: Option<&Post>) -> Option<String> {
    let post = resolve_post(ctx, post);
    let t = match &post {
        None => Value::Bool(false),
        Some(p) => {
            let f = if format.is_empty() {
                get_option_str(ctx, "date_format")
            } else {
                format.to_string()
            };
            get_post_modified_time(ctx, &f, false, Some(p), true)
                .map(Value::String)
                .unwrap_or(Value::Bool(false))
        }
    };
    let v = apply_filters(
        ctx,
        "get_the_modified_date",
        t,
        &[json!(format), post_arg(&post)],
    );
    if v == Value::Bool(false) {
        None
    } else {
        Some(vs(&v))
    }
}

/// `the_time( $format )`.
pub fn the_time(ctx: &Ctx, format: &str) {
    let t = get_the_time(ctx, format, None)
        .map(Value::String)
        .unwrap_or(Value::Bool(false));
    ctx.echo(&vs(&apply_filters(ctx, "the_time", t, &[json!(format)])));
}

/// `get_the_time( $format, $post )`.
pub fn get_the_time(ctx: &Ctx, format: &str, post: Option<&Post>) -> Option<String> {
    let post = resolve_post(ctx, post)?;
    let f = if format.is_empty() {
        get_option_str(ctx, "time_format")
    } else {
        format.to_string()
    };
    let t = get_post_time(ctx, &f, false, Some(&post), true)
        .map(Value::String)
        .unwrap_or(Value::Bool(false));
    Some(vs(&apply_filters(
        ctx,
        "get_the_time",
        t,
        &[json!(format), post.to_value()],
    )))
}

/// `get_post_datetime( $post, $field, $source )` (`field` = `date` | `modified`,
/// `source` = `local` | `gmt`).
pub fn get_post_datetime(
    ctx: &Ctx,
    post: Option<&Post>,
    field: &str,
    source: &str,
) -> Option<DateTime> {
    let post = resolve_post(ctx, post)?;
    let wp_tz = rf_l10n::wp_timezone(ctx);
    let (time, tz) = if source == "gmt" {
        (
            if field == "modified" {
                post.post_modified_gmt.clone()
            } else {
                post.post_date_gmt.clone()
            },
            TimeZone::utc(),
        )
    } else {
        (
            if field == "modified" {
                post.post_modified.clone()
            } else {
                post.post_date.clone()
            },
            wp_tz.clone(),
        )
    };
    if time.is_empty() || time == "0000-00-00 00:00:00" {
        return None;
    }
    let b = time.as_bytes();
    let ok = b.len() == 19
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b' '
        && b[13] == b':'
        && b[16] == b':';
    if !ok {
        return None;
    }
    let dt = DateTime::create(&time, &tz, rf_l10n::now(ctx))?;
    Some(dt.with_timezone(wp_tz))
}

/// `get_post_timestamp( $post, $field )`.
pub fn get_post_timestamp(ctx: &Ctx, post: Option<&Post>, field: &str) -> Option<i64> {
    get_post_datetime(ctx, post, field, "local").map(|d| d.get_timestamp())
}

fn post_time(
    ctx: &Ctx,
    field: &str,
    filter: &str,
    format: &str,
    gmt: bool,
    post: Option<&Post>,
    translate: bool,
) -> Option<String> {
    let post = resolve_post(ctx, post)?;
    let dt = get_post_datetime(ctx, Some(&post), field, if gmt { "gmt" } else { "local" })?;
    let t = if format == "U" || format == "G" {
        let mut ts = dt.get_timestamp();
        if !gmt {
            ts += dt.get_offset() as i64;
        }
        json!(ts)
    } else if translate {
        let utc = TimeZone::utc();
        json!(rf_l10n::wp_date(
            ctx,
            format,
            Some(dt.get_timestamp()),
            if gmt { Some(&utc) } else { None }
        ))
    } else {
        let dt = if gmt {
            dt.with_timezone(TimeZone::utc())
        } else {
            dt
        };
        json!(dt.format(format))
    };
    Some(vs(&apply_filters(
        ctx,
        filter,
        t,
        &[json!(format), json!(gmt)],
    )))
}

/// `get_post_time( $format, $gmt, $post, $translate )`.
pub fn get_post_time(
    ctx: &Ctx,
    format: &str,
    gmt: bool,
    post: Option<&Post>,
    translate: bool,
) -> Option<String> {
    post_time(ctx, "date", "get_post_time", format, gmt, post, translate)
}

/// `get_post_modified_time( $format, $gmt, $post, $translate )`.
pub fn get_post_modified_time(
    ctx: &Ctx,
    format: &str,
    gmt: bool,
    post: Option<&Post>,
    translate: bool,
) -> Option<String> {
    post_time(
        ctx,
        "modified",
        "get_post_modified_time",
        format,
        gmt,
        post,
        translate,
    )
}

/// `the_modified_time( $format )`.
pub fn the_modified_time(ctx: &Ctx, format: &str) {
    let t = get_the_modified_time(ctx, format, None)
        .map(Value::String)
        .unwrap_or(Value::Bool(false));
    ctx.echo(&vs(&apply_filters(
        ctx,
        "the_modified_time",
        t,
        &[json!(format)],
    )));
}

/// `get_the_modified_time( $format, $post )` (filtered even without a post).
pub fn get_the_modified_time(ctx: &Ctx, format: &str, post: Option<&Post>) -> Option<String> {
    let post = resolve_post(ctx, post);
    let t = match &post {
        None => Value::Bool(false),
        Some(p) => {
            let f = if format.is_empty() {
                get_option_str(ctx, "time_format")
            } else {
                format.to_string()
            };
            get_post_modified_time(ctx, &f, false, Some(p), true)
                .map(Value::String)
                .unwrap_or(Value::Bool(false))
        }
    };
    let v = apply_filters(
        ctx,
        "get_the_modified_time",
        t,
        &[json!(format), post_arg(&post)],
    );
    if v == Value::Bool(false) {
        None
    } else {
        Some(vs(&v))
    }
}

/// `the_weekday()`.
pub fn the_weekday(ctx: &Ctx) {
    let Some(p) = resolve_post(ctx, None) else {
        return;
    };
    let w = get_post_time(ctx, "w", false, Some(&p), false).unwrap_or_default();
    let wd = wp_locale(ctx)
        .get_weekday(intval(&w).max(0) as usize)
        .to_string();
    ctx.echo(&apply_filters_str(ctx, "the_weekday", wd, &[]));
}

/// `the_weekday_date( $before, $after )`.
pub fn the_weekday_date(ctx: &Ctx, before: &str, after: &str) {
    let Some(p) = resolve_post(ctx, None) else {
        return;
    };
    let mut s = String::new();
    if with_globals(ctx, |g| g.currentday != g.previousweekday) {
        let w = get_post_time(ctx, "w", false, Some(&p), false).unwrap_or_default();
        s = format!(
            "{before}{}{after}",
            wp_locale(ctx).get_weekday(intval(&w).max(0) as usize)
        );
        with_globals_mut(ctx, |g| g.previousweekday = g.currentday.clone());
    }
    ctx.echo(&apply_filters_str(
        ctx,
        "the_weekday_date",
        s,
        &[json!(before), json!(after)],
    ));
}

// ---------------------------------------------------------------------------------------
// paginate_links
// ---------------------------------------------------------------------------------------

fn html_entity_decode(s: &str) -> String {
    s.replace("&#038;", "&")
        .replace("&#38;", "&")
        .replace("&#039;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// `paginate_links( $args )`: `None` = fewer than 2 pages; a string, or an array of links
/// for `type => array`.
pub fn paginate_links(ctx: &Ctx, args: &Value) -> Option<Value> {
    let prov = provider(ctx);
    let pagenum_link = html_entity_decode(&get_pagenum_link(ctx, 1, true));
    let url_parts: Vec<&str> = pagenum_link.split('?').collect();
    let total = crate::state::main_query(ctx).max_num_pages();
    let paged = c::get_query_var(ctx, "paged", json!(""));
    let current = if truthy(&paged) {
        value_intval(&paged)
    } else {
        1
    };
    let using = prov.using_permalinks(ctx);
    let trailing = prov.use_trailing_slashes(ctx);
    let mut base = if using && !trailing {
        rf_core::util::untrailingslashit(url_parts[0])
    } else {
        rf_core::util::trailingslashit(url_parts[0])
    };
    base.push_str("%_%");
    let mut format = if prov.using_index_permalinks(ctx) && !base.contains("index.php") {
        "index.php/".to_string()
    } else {
        String::new()
    };
    if using {
        format.push_str(&crate::links::user_trailingslashit(
            ctx,
            &format!("{}/%#%", prov.pagination_base(ctx)),
            "paged",
        ));
    } else {
        format.push_str("?paged=%#%");
    }
    if using && !trailing {
        format = format!("/{}", format.trim_start_matches('/'));
    }
    let defaults = json!({
        "base": base, "format": format, "total": total, "current": current, "aria_current": "page",
        "show_all": false, "prev_next": true, "prev_text": __(ctx, "&laquo; Previous", "default"),
        "next_text": __(ctx, "Next &raquo;", "default"), "end_size": 1, "mid_size": 2, "type": "plain",
        "add_args": [], "add_fragment": "", "before_page_number": "", "after_page_number": "",
    });
    let mut a = wp_parse_args(args, &defaults)
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut add_args: Map<String, Value> = match get(&a, "add_args") {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Some(q) = url_parts.get(1) {
        let fmt_url = get_s(&a, "base").replace("%_%", &get_s(&a, "format"));
        let format_query = fmt_url.split('?').nth(1).unwrap_or("").to_string();
        let format_args = rf_formatting::text::wp_parse_str(ctx, &format_query);
        let mut url_args = rf_formatting::text::wp_parse_str(ctx, q)
            .as_object()
            .cloned()
            .unwrap_or_default();
        if let Value::Object(fm) = &format_args {
            for k in fm.keys() {
                url_args.shift_remove(k);
            }
        }
        if let Value::Object(enc) = rf_formatting::text::urlencode_deep(&Value::Object(url_args)) {
            for (k, v) in enc {
                add_args.insert(k, v);
            }
        }
        a.insert("add_args".into(), Value::Object(add_args.clone()));
    }
    let total = value_intval(&get(&a, "total"));
    if total < 2 {
        return None;
    }
    let current = value_intval(&get(&a, "current"));
    let end_size = value_intval(&get(&a, "end_size")).max(1);
    let mut mid_size = value_intval(&get(&a, "mid_size"));
    if mid_size < 0 {
        mid_size = 2;
    }
    let base = get_s(&a, "base");
    let fmt = get_s(&a, "format");
    let frag = get_s(&a, "add_fragment");
    let make = |n: i64, use_format: bool| -> String {
        let mut link = base
            .replace("%_%", if use_format { &fmt } else { "" })
            .replace("%#%", &n.to_string());
        if !add_args.is_empty() {
            let pairs: Vec<(&str, Option<Value>)> = add_args
                .iter()
                .map(|(k, v)| (k.as_str(), Some(v.clone())))
                .collect();
            link = add_query_arg_values(&pairs, &link);
        }
        link.push_str(&frag);
        esc_url(ctx, &apply_filters_str(ctx, "paginate_links", link, &[]))
    };
    let (bp, ap) = (
        get_s(&a, "before_page_number"),
        get_s(&a, "after_page_number"),
    );
    let show_all = truthy(&get(&a, "show_all"));
    let prev_next = truthy(&get(&a, "prev_next"));
    let mut links: Vec<String> = Vec::new();
    let mut dots = false;
    if prev_next && current != 0 && 1 < current {
        links.push(format!(
            "<a class=\"prev page-numbers\" href=\"{}\">{}</a>",
            make(current - 1, current != 2),
            get_s(&a, "prev_text")
        ));
    }
    for n in 1..=total {
        if n == current {
            links.push(format!(
                "<span aria-current=\"{}\" class=\"page-numbers current\">{bp}{}{ap}</span>",
                esc_attr(ctx, &get_s(&a, "aria_current")),
                rf_l10n::number_format_i18n(ctx, n as f64, 0)
            ));
            dots = true;
        } else if show_all
            || n <= end_size
            || (current != 0 && n >= current - mid_size && n <= current + mid_size)
            || n > total - end_size
        {
            links.push(format!(
                "<a class=\"page-numbers\" href=\"{}\">{bp}{}{ap}</a>",
                make(n, n != 1),
                rf_l10n::number_format_i18n(ctx, n as f64, 0)
            ));
            dots = true;
        } else if dots && !show_all {
            links.push(format!(
                "<span class=\"page-numbers dots\">{}</span>",
                __(ctx, "&hellip;", "default")
            ));
            dots = false;
        }
    }
    if prev_next && current != 0 && current < total {
        links.push(format!(
            "<a class=\"next page-numbers\" href=\"{}\">{}</a>",
            make(current + 1, true),
            get_s(&a, "next_text")
        ));
    }
    let r = match get_s(&a, "type").as_str() {
        "array" => return Some(json!(links)),
        "list" => format!(
            "<ul class='page-numbers'>\n\t<li>{}</li>\n</ul>\n",
            links.join("</li>\n\t<li>")
        ),
        _ => links.join("\n"),
    };
    Some(apply_filters(
        ctx,
        "paginate_links_output",
        json!(r),
        &[Value::Object(a)],
    ))
}

// ---------------------------------------------------------------------------------------
// Feed links (wp_head)
// ---------------------------------------------------------------------------------------

fn feed_link_tag(ctx: &Ctx, title: &str, href: &str) -> String {
    format!(
        "<link rel=\"alternate\" type=\"{}\" title=\"{}\" href=\"{}\" />\n",
        crate::links::feed_content_type(ctx, ""),
        esc_attr(ctx, title),
        esc_url(ctx, href)
    )
}

/// `feed_links( $args )` (`wp_head` priority 2): the site posts / comments feed links
/// when the theme supports `automatic-feed-links`. Echoes and returns the markup.
pub fn feed_links(ctx: &Ctx, args: &Value) -> String {
    if !theme(ctx).current_theme_supports(ctx, "automatic-feed-links") {
        return String::new();
    }
    let defaults = json!({
        "separator": _x(ctx, "&raquo;", "feed link", "default"),
        "feedtitle": __(ctx, "%1$s %2$s Feed", "default"),
        "comstitle": __(ctx, "%1$s %2$s Comments Feed", "default"),
    });
    let a = crate::util::to_map(&apply_filters(
        ctx,
        "feed_links_args",
        wp_parse_args(args, &defaults),
        &[],
    ));
    let name = get_option_str(ctx, "blogname");
    let sep = get_s(&a, "separator");
    let mut out = String::new();
    if rf_core::hooks::apply_filters_bool(ctx, "feed_links_show_posts_feed", true, &[]) {
        out.push_str(&feed_link_tag(
            ctx,
            &sprintf(&get_s(&a, "feedtitle"), &[&name, &sep]),
            &crate::links::get_feed_link(ctx, ""),
        ));
    }
    if rf_core::hooks::apply_filters_bool(ctx, "feed_links_show_comments_feed", true, &[]) {
        out.push_str(&feed_link_tag(
            ctx,
            &sprintf(&get_s(&a, "comstitle"), &[&name, &sep]),
            &crate::links::get_feed_link(
                ctx,
                &format!("comments_{}", crate::query::get_default_feed(ctx)),
            ),
        ));
    }
    ctx.echo(&out);
    out
}

/// `feed_links_extra( $args )` (`wp_head` priority 3): the feed link of the current
/// singular post's comments, post type archive, category, tag, term, author or search.
/// Echoes and returns the markup.
pub fn feed_links_extra(ctx: &Ctx, args: &Value) -> String {
    let defaults = json!({
        "separator": _x(ctx, "&raquo;", "feed link", "default"),
        "singletitle": __(ctx, "%1$s %2$s %3$s Comments Feed", "default"),
        "cattitle": __(ctx, "%1$s %2$s %3$s Category Feed", "default"),
        "tagtitle": __(ctx, "%1$s %2$s %3$s Tag Feed", "default"),
        "taxtitle": __(ctx, "%1$s %2$s %3$s %4$s Feed", "default"),
        "authortitle": __(ctx, "%1$s %2$s Posts by %3$s Feed", "default"),
        "searchtitle": __(ctx, "%1$s %2$s Search Results for &#8220;%3$s&#8221; Feed", "default"),
        "posttypetitle": __(ctx, "%1$s %2$s %3$s Feed", "default"),
    });
    let a = crate::util::to_map(&apply_filters(
        ctx,
        "feed_links_extra_args",
        wp_parse_args(args, &defaults),
        &[],
    ));
    let name = get_option_str(ctx, "blogname");
    let sep = get_s(&a, "separator");
    let show =
        |hook: &str, default: bool| rf_core::hooks::apply_filters_bool(ctx, hook, default, &[]);
    let qo = c::get_queried_object(ctx);
    let mut title: Option<String> = None;
    let mut href: Option<String> = None;
    if let Some(post) = qo
        .as_ref()
        .and_then(|q| q.as_post())
        .filter(|_| c::is_singular(ctx, c::NO_ARG))
    {
        let show_comments_feed = show("feed_links_show_comments_feed", true);
        let show_post = show(
            "feed_links_extra_show_post_comments_feed",
            show_comments_feed,
        );
        if show_post
            && (rf_models::comments::comments_open(ctx, post.id).unwrap_or(false)
                || rf_models::comments::pings_open(ctx, post.id).unwrap_or(false)
                || post.comment_count > 0)
        {
            let t = crate::post_template::get_the_title_attribute(ctx, "", "", Some(post));
            title = Some(sprintf(&get_s(&a, "singletitle"), &[&name, &sep, &t]));
            let l = crate::links::get_post_comments_feed_link(ctx, post.id, "");
            if !l.is_empty() {
                href = Some(l);
            }
        }
    } else if c::is_post_type_archive(ctx, c::NO_ARG) {
        if show("feed_links_extra_show_post_type_archive_feed", true) {
            let pt = query_post_type(ctx);
            if let Some(obj) = rf_models::post_types::get_post_type_object(ctx, &pt) {
                let label = obj.labels.get("name").cloned().unwrap_or_default();
                title = Some(sprintf(&get_s(&a, "posttypetitle"), &[&name, &sep, &label]));
                href = Some(
                    crate::links::get_post_type_archive_feed_link(ctx, &obj.name, "")
                        .unwrap_or_default(),
                );
            }
        }
    } else if c::is_category(ctx, c::NO_ARG) {
        if show("feed_links_extra_show_category_feed", true)
            && let Some(t) = qo.as_ref().and_then(|q| q.as_term())
        {
            title = Some(sprintf(&get_s(&a, "cattitle"), &[&name, &sep, &t.name]));
            href = Some(crate::walker::get_term_feed_link(ctx, t, ""));
        }
    } else if c::is_tag(ctx, c::NO_ARG) {
        if show("feed_links_extra_show_tag_feed", true)
            && let Some(t) = qo.as_ref().and_then(|q| q.as_term())
        {
            title = Some(sprintf(&get_s(&a, "tagtitle"), &[&name, &sep, &t.name]));
            href = Some(crate::walker::get_term_feed_link(ctx, t, ""));
        }
    } else if c::is_tax(ctx, c::NO_ARG, c::NO_ARG) {
        if show("feed_links_extra_show_tax_feed", true)
            && let Some(t) = qo.as_ref().and_then(|q| q.as_term())
        {
            let singular = rf_models::taxonomies::get_taxonomy(ctx, &t.taxonomy)
                .and_then(|tx| tx.labels.get("singular_name").cloned())
                .unwrap_or_default();
            title = Some(sprintf(
                &get_s(&a, "taxtitle"),
                &[&name, &sep, &t.name, &singular],
            ));
            href = Some(crate::walker::get_term_feed_link(ctx, t, ""));
        }
    } else if c::is_author(ctx, c::NO_ARG) {
        if show("feed_links_extra_show_author_feed", true) {
            let author_id = value_intval(&c::get_query_var(ctx, "author", json!(""))).max(0) as u64;
            let dn = get_the_author_meta(ctx, "display_name", author_id);
            title = Some(sprintf(&get_s(&a, "authortitle"), &[&name, &sep, &dn]));
            href = Some(crate::links::get_author_feed_link(ctx, author_id, ""));
        }
    } else if c::is_search(ctx) && show("feed_links_extra_show_search_feed", true) {
        let q = get_search_query(ctx, false);
        title = Some(sprintf(&get_s(&a, "searchtitle"), &[&name, &sep, &q]));
        href = Some(crate::links::get_search_feed_link(ctx, "", ""));
    }
    let mut out = String::new();
    if let (Some(t), Some(h)) = (title, href) {
        out = feed_link_tag(ctx, &t, &h);
        ctx.echo(&out);
    }
    out
}

/// `get_search_form( $args )`: the theme's `searchform.php` (rendered by the
/// [`crate::template::TemplateResolver`]) or the default HTML5 / XHTML form. `args` may be
/// a map (`echo`, `aria_label`) or, legacy, a boolean `echo`. Echoes when `echo` is truthy
/// and returns the markup in every case (PHP returns it only when not echoing).
pub fn get_search_form(ctx: &Ctx, args: &Value) -> String {
    rf_core::hooks::do_action(ctx, "pre_get_search_form", std::slice::from_ref(args));
    let (echo, args) = match args {
        Value::Object(_) | Value::Array(_) => (true, args.clone()),
        Value::Null => (true, json!({})),
        v => (truthy(v), json!({})),
    };
    let defaults = json!({"echo": echo, "aria_label": ""});
    let parsed = apply_filters(
        ctx,
        "search_form_args",
        wp_parse_args(&args, &defaults),
        &[],
    );
    let mut a = crate::util::to_map(&defaults);
    a.extend(crate::util::to_map(&parsed));
    let av = Value::Object(a.clone());
    let format = if crate::bridge::current_theme_supports_type(ctx, "html5", "search-form") {
        "html5"
    } else {
        "xhtml"
    };
    let format = vs(&apply_filters(
        ctx,
        "search_form_format",
        json!(format),
        std::slice::from_ref(&av),
    ));
    let tpl = crate::template::locate_template(ctx, &["searchform.php".to_string()]);
    let form = if !tpl.is_empty() {
        let r = crate::template::resolver(ctx);
        ctx.capture(|| r.render_template(ctx, &tpl, &av))
    } else {
        let aria = if truthy(&get(&a, "aria_label")) {
            format!(
                "aria-label=\"{}\" ",
                esc_attr(ctx, &get_s(&a, "aria_label"))
            )
        } else {
            String::new()
        };
        let action = esc_url(ctx, &rf_core::links::home_url(ctx, "/"));
        let search_for = _x(ctx, "Search for:", "label", "default");
        let submit = esc_attr(ctx, &_x(ctx, "Search", "submit button", "default"));
        let q = get_search_query(ctx, true);
        if format == "html5" {
            format!(
                "<form role=\"search\" {aria}method=\"get\" class=\"search-form\" action=\"{action}\">\n\t\t\t\t<label>\n\t\t\t\t\t<span class=\"screen-reader-text\">{search_for}</span>\n\t\t\t\t\t<input type=\"search\" class=\"search-field\" placeholder=\"{}\" value=\"{q}\" name=\"s\" />\n\t\t\t\t</label>\n\t\t\t\t<input type=\"submit\" class=\"search-submit\" value=\"{submit}\" />\n\t\t\t</form>",
                esc_attr(ctx, &_x(ctx, "Search &hellip;", "placeholder", "default"))
            )
        } else {
            format!(
                "<form role=\"search\" {aria}method=\"get\" id=\"searchform\" class=\"searchform\" action=\"{action}\">\n\t\t\t\t<div>\n\t\t\t\t\t<label class=\"screen-reader-text\" for=\"s\">{search_for}</label>\n\t\t\t\t\t<input type=\"text\" value=\"{q}\" name=\"s\" id=\"s\" />\n\t\t\t\t\t<input type=\"submit\" id=\"searchsubmit\" value=\"{submit}\" />\n\t\t\t\t</div>\n\t\t\t</form>"
            )
        }
    };
    let result = apply_filters(ctx, "get_search_form", json!(form), &[av]);
    let result = if result.is_null() { form } else { vs(&result) };
    if truthy(&get(&a, "echo")) {
        ctx.echo(&result);
    }
    result
}
