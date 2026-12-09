//! `wp-links-opml.php` and `get_bookmarks()` (`wp-includes/bookmark.php`).

use crate::util::{__, esc_attr, esc_url, get_bloginfo, sprintf};
use rf_core::db::DbRow;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::options::get_option_str;
use rf_core::php::{serialize, to_php_string, truthy, value_intval};
use rf_core::{Ctx, Response, RfResult, Value, json};

/// `wp_parse_id_list( $list )`.
fn wp_parse_id_list(v: &Value) -> Vec<u64> {
    let items: Vec<String> = match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        other => to_php_string(other).split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).map(str::to_string).collect(),
    };
    let mut out: Vec<u64> = vec![];
    for i in items {
        let n = rf_core::php::intval(&i).unsigned_abs();
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// `get_bookmarks( $args )`: rows of `wp_links` (as `Value` objects). Supports every
/// argument of the PHP function (`orderby`, `order`, `limit`, `category`, `category_name`,
/// `hide_invisible`, `show_updated`, `include`, `exclude`, `search`). Hook: `get_bookmarks`.
pub fn get_bookmarks(ctx: &Ctx, args: &Value) -> RfResult<Vec<Value>> {
    let defaults = json!({
        "orderby": "name", "order": "ASC", "limit": -1, "category": "", "category_name": "",
        "hide_invisible": 1, "show_updated": 0, "include": "", "exclude": "", "search": "",
    });
    let mut a = match rf_core::util::wp_parse_args(args, &defaults) {
        Value::Object(m) => m,
        _ => rf_core::Map::new(),
    };
    let key = rf_core::util::md5_hex(serialize(&Value::Object(a.clone())).as_bytes());
    let cache_key = format!("get_bookmarks:{key}");
    let orderby_is_rand = a.get("orderby").map(to_php_string).as_deref() == Some("rand");
    if !orderby_is_rand {
        let cached = ctx.cache.borrow_mut().get(&cache_key, "bookmark");
        if let Some(Value::Array(rows)) = cached {
            let rows = rows.clone();
            return Ok(filter_bookmarks(ctx, rows, &a));
        }
    }
    let db = ctx.db();
    let links = db.links();
    let mut inclusions = String::new();
    if a.get("include").is_some_and(truthy) {
        a.insert("exclude".into(), json!(""));
        a.insert("category".into(), json!(""));
        a.insert("category_name".into(), json!(""));
        for id in wp_parse_id_list(&a["include"]) {
            if inclusions.is_empty() {
                inclusions = format!(" AND ( link_id = {id} ");
            } else {
                inclusions += &format!(" OR link_id = {id} ");
            }
        }
    }
    if !inclusions.is_empty() {
        inclusions.push(')');
    }
    let mut exclusions = String::new();
    if a.get("exclude").is_some_and(truthy) {
        for id in wp_parse_id_list(&a["exclude"]) {
            if exclusions.is_empty() {
                exclusions = format!(" AND ( link_id <> {id} ");
            } else {
                exclusions += &format!(" AND link_id <> {id} ");
            }
        }
    }
    if !exclusions.is_empty() {
        exclusions.push(')');
    }
    if a.get("category_name").is_some_and(truthy) {
        let name = to_php_string(&a["category_name"]);
        let tt = db.get_var(
            &format!(
                "SELECT t.term_id FROM {} AS t INNER JOIN {} AS tt ON t.term_id = tt.term_id WHERE tt.taxonomy = 'link_category' AND t.name = ? LIMIT 1",
                db.terms(),
                db.term_taxonomy()
            ),
            (name,),
        )?;
        match tt {
            Some(id) => {
                a.insert("category".into(), json!(id));
            }
            None => {
                ctx.cache.borrow_mut().set(&cache_key, json!([]), "bookmark");
                return Ok(filter_bookmarks(ctx, vec![], &a));
            }
        }
    }
    let mut search = String::new();
    let mut params: Vec<String> = vec![];
    if a.get("search").is_some_and(truthy) {
        let like = format!("%{}%", rf_core::db::esc_like(&to_php_string(&a["search"])));
        search = " AND ( (link_url LIKE ?) OR (link_name LIKE ?) OR (link_description LIKE ?) ) ".into();
        params = vec![like.clone(), like.clone(), like];
    }
    let mut category_query = String::new();
    let mut join = String::new();
    if a.get("category").is_some_and(truthy) {
        for id in wp_parse_id_list(&a["category"]) {
            if category_query.is_empty() {
                category_query = format!(" AND ( tt.term_id = {id} ");
            } else {
                category_query += &format!(" OR tt.term_id = {id} ");
            }
        }
    }
    if !category_query.is_empty() {
        category_query += ") AND taxonomy = 'link_category'";
        join = format!(
            " INNER JOIN {} AS tr ON ({links}.link_id = tr.object_id) INNER JOIN {} as tt ON tt.term_taxonomy_id = tr.term_taxonomy_id",
            db.term_relationships(),
            db.term_taxonomy()
        );
    }
    let show_updated = a.get("show_updated").is_some_and(truthy);
    let recently_updated_test =
        if show_updated { ", IF (DATE_ADD(link_updated, INTERVAL 120 MINUTE) >= NOW(), 1,0) as recently_updated " } else { "" };
    let get_updated = if show_updated { ", UNIX_TIMESTAMP(link_updated) AS link_updated_f " } else { "" };
    let mut orderby = a.get("orderby").map(to_php_string).unwrap_or_default().to_lowercase();
    let mut length = "";
    match orderby.as_str() {
        "length" => length = ", CHAR_LENGTH(link_name) AS length",
        "rand" => orderby = "rand()".into(),
        "link_id" => orderby = format!("{links}.link_id"),
        _ => {
            const KEYS: &[&str] = &[
                "link_id", "link_name", "link_url", "link_visible", "link_rating", "link_owner", "link_updated", "link_notes",
                "link_description",
            ];
            let mut params: Vec<String> = vec![];
            for p in orderby.split(',') {
                let p = crate::util::php_trim(p);
                let prefixed = format!("link_{p}");
                if KEYS.contains(&prefixed.as_str()) {
                    params.push(prefixed);
                } else if KEYS.contains(&p) {
                    params.push(p.to_string());
                }
            }
            orderby = params.join(",");
        }
    }
    if orderby.is_empty() {
        orderby = "link_name".into();
    }
    let mut order = a.get("order").map(to_php_string).unwrap_or_default().to_uppercase();
    if !order.is_empty() && order != "ASC" && order != "DESC" {
        order = "ASC".into();
    }
    let visible = if a.get("hide_invisible").is_some_and(truthy) { "AND link_visible = 'Y'" } else { "" };
    let mut query = format!("SELECT * {length} {recently_updated_test} {get_updated} FROM {links} {join} WHERE 1=1 {visible} {category_query}");
    query += &format!(" {exclusions} {inclusions} {search}");
    query += &format!(" ORDER BY {orderby} {order}");
    let limit = a.get("limit").map(value_intval).unwrap_or(-1);
    if limit != -1 {
        query += &format!(" LIMIT {}", limit.unsigned_abs());
    }
    let rows: Vec<Value> = db.get_results(&query, params)?.iter().map(DbRow::to_value).collect();
    if orderby != "rand()" {
        ctx.cache.borrow_mut().set(&cache_key, Value::Array(rows.clone()), "bookmark");
    }
    Ok(filter_bookmarks(ctx, rows, &a))
}

fn filter_bookmarks(ctx: &Ctx, rows: Vec<Value>, args: &rf_core::Map<String, Value>) -> Vec<Value> {
    match apply_filters(ctx, "get_bookmarks", Value::Array(rows), &[Value::Object(args.clone())]) {
        Value::Array(a) => a,
        Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
        _ => vec![],
    }
}

/// The `wp-links-opml.php` handler.
pub fn wp_links_opml_php(ctx: &Ctx) -> RfResult<Response> {
    let r = opml_inner(ctx).map(|_| Response::new(200));
    crate::util::respond(ctx, r)
}

fn opml_inner(ctx: &Ctx) -> RfResult<()> {
    ctx.header("Content-Type", &format!("text/xml; charset={}", get_option_str(ctx, "blog_charset")));
    let mut link_cat = String::new();
    if let Some(c) = ctx.req.query("link_cat").filter(|c| !c.is_empty() && *c != "0") {
        link_cat = c.to_string();
        if link_cat != "all" && link_cat != "0" {
            link_cat = rf_core::php::intval(&rf_core::util::urldecode(&link_cat)).unsigned_abs().to_string();
        }
    }
    let out = |s: &str| crate::util::echo(ctx, s);
    out("<?xml version=\"1.0\"?>\n");
    out("<opml version=\"1.0\">\n\t<head>\n\t\t<title>\n\t\t");
    out(&sprintf(&__(ctx, "Links for %s"), &[&esc_attr(ctx, &get_bloginfo(ctx, "name", true))]));
    out("\t\t</title>\n\t\t<dateCreated>");
    out(&chrono::Utc::now().format("%a, %d %b %Y %H:%M:%S").to_string());
    out(" GMT</dateCreated>\n\t\t");
    crate::util::do_action_out(ctx, "opml_head", &[]);
    out("\t</head>\n\t<body>\n");
    let mut cat_args = json!({"taxonomy": "link_category", "hierarchical": 0});
    if !(link_cat.is_empty() || link_cat == "0") {
        cat_args["include"] = json!(link_cat);
    }
    let cats = rf_models::terms::get_categories(ctx, &cat_args)?;
    for cat in cats {
        let catname = apply_filters_str(ctx, "link_category", &cat.name, &[]);
        out(&format!("<outline type=\"category\" title=\"{}\">\n\t", esc_attr(ctx, &catname)));
        for bookmark in get_bookmarks(ctx, &json!({"category": cat.term_id}))? {
            let field = |k: &str| bookmark.get(k).map(to_php_string).unwrap_or_default();
            let title = apply_filters_str(ctx, "link_title", field("link_name"), &[]);
            let updated = field("link_updated");
            out(&format!(
                "<outline text=\"{}\" type=\"link\" xmlUrl=\"{}\" htmlUrl=\"{}\" updated=\"\n\t\t\t\t\t\t\t{}\" />\n\t\t",
                esc_attr(ctx, &title),
                esc_url(ctx, &field("link_rss")),
                esc_url(ctx, &field("link_url")),
                if updated != "0000-00-00 00:00:00" { updated.as_str() } else { "" },
            ));
        }
        out("</outline>\n\t");
    }
    out("</body>\n</opml>\n");
    Ok(())
}

/// Default `opml_head` callback: `the_generator()` with the type derived from the current
/// action (`opml_head` → `comment`): `<!-- generator="WordPress/x.y.z" -->`.
pub fn opml_the_generator(ctx: &Ctx) {
    let generator = format!("<!-- generator=\"WordPress/{}\" -->", esc_attr(ctx, &get_bloginfo(ctx, "version", false)));
    let generator = apply_filters_str(ctx, "the_generator", &generator, &[json!("comment")]);
    crate::util::echo(ctx, &format!("{generator}\n"));
}
