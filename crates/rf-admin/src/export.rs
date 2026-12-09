//! WordPress export API (wp-admin/includes/export.php): `export_wp()` and the `wxr_*`
//! helpers that write a WXR 1.2 file, plus the feed bits it relies on (`get_bloginfo_rss()`,
//! `the_generator()`).

use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::wp_parse_args;
use rf_core::{Ctx, Response, RfResult, Value, json};
use rf_l10n::{DateTime, TimeZone};
use rf_models::types::Term;

/// `WXR_VERSION`.
pub const WXR_VERSION: &str = "1.2";

/// PHP `gmdate( $format, $ts )`.
fn gmdate(format: &str, ts: i64) -> String {
    DateTime::from_timestamp(ts, TimeZone::utc()).format(format)
}

/// `get_bloginfo_rss( $show )`.
pub fn get_bloginfo_rss(ctx: &Ctx, show: &str) -> String {
    let info = rf_formatting::phpfn::strip_tags(&get_bloginfo(ctx, show));
    apply_filters_str(ctx, "get_bloginfo_rss", rf_formatting::texturize::convert_chars(&info), &[json!(show)])
}

/// `bloginfo_rss( $show )` (returns what PHP echoes).
pub fn bloginfo_rss(ctx: &Ctx, show: &str) -> String {
    apply_filters_str(ctx, "bloginfo_rss", get_bloginfo_rss(ctx, show), &[json!(show)])
}

/// `get_the_generator( $type )` for the `rss2` and `export` types.
pub fn get_the_generator(ctx: &Ctx, kind: &str) -> String {
    let generator = match kind {
        "rss2" => format!("<generator>https://wordpress.org/?v={}</generator>", esc_attr(ctx, &get_bloginfo_rss(ctx, "version"))),
        "export" => format!("<!-- generator=\"WordPress/{}\" created=\"{}\" -->", esc_attr(ctx, &get_bloginfo(ctx, "version")), gmdate("Y-m-d H:i", ctx.time())),
        _ => String::new(),
    };
    apply_filters_str(ctx, &format!("get_the_generator_{kind}"), generator, &[json!(kind)])
}

/// `the_generator( $type )`.
pub fn the_generator(ctx: &Ctx, kind: &str) {
    let g = apply_filters_str(ctx, "the_generator", get_the_generator(ctx, kind), &[json!(kind)]);
    ctx.echo(&format!("{g}\n"));
}

/// `wxr_cdata( $str )`.
pub fn wxr_cdata(s: &str) -> String {
    format!("<![CDATA[{}]]>", s.replace("]]>", "]]]]><![CDATA[>"))
}

/// `wxr_site_url()` (single site: `get_bloginfo_rss( 'url' )`).
pub fn wxr_site_url(ctx: &Ctx) -> String {
    get_bloginfo_rss(ctx, "url")
}

fn php_empty(s: &str) -> bool {
    s.is_empty() || s == "0"
}

fn named(tag: &str, indent: &str, v: &str) -> String {
    if php_empty(v) { String::new() } else { format!("{indent}<wp:{tag}>{}</wp:{tag}>\n", wxr_cdata(v)) }
}

/// `wxr_term_meta( $term )`.
pub fn wxr_term_meta(ctx: &Ctx, term_id: u64) -> RfResult<String> {
    let mut out = String::new();
    for meta in ctx.db().get_results(&format!("SELECT * FROM {} WHERE term_id = ?", ctx.db().termmeta()), (term_id,))? {
        if !truthy(&apply_filters(ctx, "wxr_export_skip_termmeta", json!(false), &[json!(meta.s("meta_key")), meta.to_value()])) {
            out.push_str(&format!(
                "\t\t<wp:termmeta>\n\t\t\t<wp:meta_key>{}</wp:meta_key>\n\t\t\t<wp:meta_value>{}</wp:meta_value>\n\t\t</wp:termmeta>\n",
                wxr_cdata(meta.s("meta_key")),
                wxr_cdata(meta.s("meta_value"))
            ));
        }
    }
    Ok(out)
}

/// `wxr_authors_list( $post_ids )`.
pub fn wxr_authors_list(ctx: &Ctx, post_ids: &[u64]) -> RfResult<String> {
    let chunks: Vec<&[u64]> = if post_ids.is_empty() { vec![&[]] } else { post_ids.chunks(20).collect() };
    let mut seen = Vec::new();
    let mut out = String::new();
    for next in chunks {
        let and = if next.is_empty() {
            String::new()
        } else {
            format!("AND ID IN ({})", next.iter().map(u64::to_string).collect::<Vec<_>>().join(", "))
        };
        let sql = format!("SELECT DISTINCT post_author FROM {} WHERE post_status != 'auto-draft' {and}", ctx.db().posts());
        for r in ctx.db().get_results(&sql, ())? {
            let Some(a) = rf_models::users::get_userdata(ctx, r.u64("post_author"))? else { continue };
            if seen.contains(&a.id) {
                continue;
            }
            seen.push(a.id);
            let meta = |k: &str| to_php_string(&rf_models::users::get_user_meta_single(ctx, a.id, k));
            out.push_str(&format!(
                "\t<wp:author><wp:author_id>{}</wp:author_id><wp:author_login>{}</wp:author_login><wp:author_email>{}</wp:author_email><wp:author_display_name>{}</wp:author_display_name><wp:author_first_name>{}</wp:author_first_name><wp:author_last_name>{}</wp:author_last_name></wp:author>\n",
                a.id,
                wxr_cdata(&a.user_login),
                wxr_cdata(&a.user_email),
                wxr_cdata(&a.display_name),
                wxr_cdata(&meta("first_name")),
                wxr_cdata(&meta("last_name"))
            ));
        }
    }
    Ok(out)
}

fn terms_of(r: RfResult<Result<rf_models::terms::query::TermsResult, rf_core::WpError>>) -> Vec<Term> {
    match r {
        Ok(Ok(rf_models::terms::query::TermsResult::Terms(t))) => t,
        _ => Vec::new(),
    }
}

/// `wp_get_nav_menus()` (without the `wp_get_nav_menus` result filter).
pub fn wp_get_nav_menus(ctx: &Ctx) -> Vec<Term> {
    terms_of(rf_models::terms::query::get_terms(ctx, &json!({"taxonomy": "nav_menu", "hide_empty": false, "orderby": "name"})))
}

/// `wxr_nav_menu_terms()`.
pub fn wxr_nav_menu_terms(ctx: &Ctx) -> String {
    wp_get_nav_menus(ctx)
        .iter()
        .map(|m| {
            format!(
                "\t<wp:term><wp:term_id>{}</wp:term_id><wp:term_taxonomy>nav_menu</wp:term_taxonomy><wp:term_slug>{}</wp:term_slug>{}</wp:term>\n",
                m.term_id,
                wxr_cdata(&m.slug),
                named("term_name", "", &m.name)
            )
        })
        .collect()
}

/// `wxr_post_taxonomy()` for one post.
pub fn wxr_post_taxonomy(ctx: &Ctx, post: &rf_models::types::Post) -> String {
    let taxes = rf_models::taxonomies::get_object_taxonomies(ctx, &[&post.post_type]);
    if taxes.is_empty() {
        return String::new();
    }
    let t: Vec<&str> = taxes.iter().map(String::as_str).collect();
    terms_of(rf_models::terms::wp_get_object_terms(ctx, &[post.id], &t, &json!({})))
        .iter()
        .map(|term| format!("\t\t<category domain=\"{}\" nicename=\"{}\">{}</category>\n", term.taxonomy, term.slug, wxr_cdata(&term.name)))
        .collect()
}

/// Order terms so that no child comes before its parent (the `array_shift` loop).
fn parents_first(mut list: std::collections::VecDeque<Term>) -> IndexMap<u64, Term> {
    let mut out: IndexMap<u64, Term> = IndexMap::new();
    let mut stalled = 0;
    while let Some(t) = list.pop_front() {
        if t.parent == 0 || out.contains_key(&t.parent) {
            out.insert(t.term_id, t);
            stalled = 0;
        } else {
            list.push_back(t);
            stalled += 1;
            // PHP loops forever on an orphan; stop instead.
            if stalled > list.len() {
                break;
            }
        }
    }
    out
}

fn date_arg(v: &Value) -> Option<String> {
    let s = to_php_string(v);
    if truthy(v) { Some(s) } else { None }
}

/// `export_wp( $args )`: the WXR download (with its `Content-Disposition` headers).
pub fn export_wp(ctx: &Ctx, args: &Value) -> RfResult<Response> {
    let defaults = json!({"content": "all", "author": false, "category": false, "start_date": false, "end_date": false, "status": false});
    let mut args = wp_parse_args(args, &defaults);
    do_action(ctx, "export_wp", &[args.clone()]);
    let db = ctx.db();
    let posts_t = db.posts();

    let mut sitename = rf_formatting::sanitize::sanitize_key(ctx, &get_bloginfo(ctx, "name"));
    if !sitename.is_empty() {
        sitename.push('.');
    }
    let date = gmdate("Y-m-d", ctx.time());
    let filename = apply_filters_str(ctx, "export_wp_filename", format!("{sitename}WordPress.{date}.xml"), &[json!(sitename), json!(date)]);

    let mut content = to_php_string(&args["content"]);
    let mut where_ = if content != "all" && let Some(pt) = rf_models::post_types::get_post_type_object(ctx, &content) {
        if !pt.can_export {
            content = "post".into();
            args["content"] = json!("post");
        }
        format!("{posts_t}.post_type = '{}'", esc_sql(&content))
    } else {
        let types = rf_models::post_types::get_post_types(ctx, &json!({"can_export": true}), "and");
        format!("{posts_t}.post_type IN ({})", types.iter().map(|t| format!("'{}'", esc_sql(t))).collect::<Vec<_>>().join(","))
    };
    let status = &args["status"];
    if truthy(status) && (content == "post" || content == "page") {
        where_.push_str(&format!(" AND {posts_t}.post_status = '{}'", esc_sql(&to_php_string(status))));
    } else {
        where_.push_str(&format!(" AND {posts_t}.post_status != 'auto-draft'"));
    }
    let mut join = String::new();
    let mut cat_term = None;
    if truthy(&args["category"])
        && content == "post"
        && let Some(term) = rf_models::terms::term_exists(ctx, &json!(value_intval(&args["category"])), "category", None)?
    {
        let tr = db.term_relationships();
        join = format!("INNER JOIN {tr} ON ({posts_t}.ID = {tr}.object_id)");
        where_.push_str(&format!(" AND {tr}.term_taxonomy_id = {}", term.term_taxonomy_id));
        cat_term = Some(term);
    }
    if ["post", "page", "attachment"].contains(&content.as_str()) {
        if truthy(&args["author"]) {
            where_.push_str(&format!(" AND {posts_t}.post_author = {}", value_intval(&args["author"])));
        }
        if let Some(s) = date_arg(&args["start_date"]) {
            let ts = rf_l10n::strtotime(&s, ctx.time()).unwrap_or(0);
            where_.push_str(&format!(" AND {posts_t}.post_date >= '{}'", gmdate("Y-m-d", ts)));
        }
        if let Some(s) = date_arg(&args["end_date"]) {
            let ts = rf_l10n::strtotime(&s, ctx.time()).unwrap_or(0);
            let ts = rf_l10n::strtotime("+1 month", ts).unwrap_or(0);
            where_.push_str(&format!(" AND {posts_t}.post_date < '{}'", gmdate("Y-m-d", ts)));
        }
    }
    let mut post_ids: Vec<u64> = db.get_col(&format!("SELECT ID FROM {posts_t} {join} WHERE {where_}"), ())?.iter().map(|s| s.parse().unwrap_or(0)).collect();

    if content != "all" && content != "attachment" {
        let mut additional = Vec::new();
        for chunk in post_ids.chunks(20) {
            let inl = chunk.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
            for id in db.get_col(&format!("\n\t\t\t\tSELECT ID\n\t\t\t\tFROM {posts_t}\n\t\t\t\tWHERE post_parent IN ({inl}) AND post_type = 'attachment'\n\t\t\t\t\t"), ())? {
                additional.push(id.parse::<u64>().unwrap_or(0));
            }
            let pm = db.postmeta();
            for v in db.get_col(&format!("\n\t\t\t\tSELECT meta_value\n\t\t\t\tFROM {pm}\n\t\t\t\tWHERE {pm}.post_id IN ({inl})\n\t\t\t\tAND {pm}.meta_key = '_thumbnail_id'\n\t\t\t\t\t"), ())? {
                let n = value_intval(&json!(v)).unsigned_abs();
                if n != 0 {
                    additional.push(n);
                }
            }
        }
        let mut merged = Vec::new();
        for id in post_ids.into_iter().chain(additional) {
            if !merged.contains(&id) {
                merged.push(id);
            }
        }
        post_ids = merged;
    }

    let mut cats: IndexMap<u64, Term> = IndexMap::new();
    let mut tags: Vec<Term> = Vec::new();
    let mut terms: IndexMap<u64, Term> = IndexMap::new();
    if let Some(t) = &cat_term {
        if let Some(cat) = rf_models::terms::get_term(ctx, t.term_id, "category")? {
            cats.insert(cat.term_id, cat);
        }
    } else if content == "all" {
        let categories = rf_models::terms::get_categories(ctx, &json!({"get": "all"}))?;
        tags = rf_models::terms::get_tags(ctx, &json!({"get": "all"}))?;
        let custom = rf_models::taxonomies::get_taxonomies(ctx, &json!({"_builtin": false}), "and");
        let custom_terms = terms_of(rf_models::terms::query::get_terms(ctx, &json!({"taxonomy": custom, "get": "all"})));
        cats = parents_first(categories.into());
        terms = parents_first(custom_terms.into());
    }

    let mut o = String::new();
    o.push_str(&format!("<?xml version=\"1.0\" encoding=\"{}\" ?>\n", get_bloginfo(ctx, "charset")));
    o.push_str(WXR_HEADER_COMMENT);
    o.push('\t');
    let generator = ctx.capture(|| the_generator(ctx, "export"));
    o.push_str(&generator);
    o.push_str(&format!(
        "<rss version=\"2.0\"\n\txmlns:excerpt=\"http://wordpress.org/export/{WXR_VERSION}/excerpt/\"\n\txmlns:content=\"http://purl.org/rss/1.0/modules/content/\"\n\txmlns:wfw=\"http://wellformedweb.org/CommentAPI/\"\n\txmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n\txmlns:wp=\"http://wordpress.org/export/{WXR_VERSION}/\"\n>\n\n<channel>\n\t<title>{}</title>\n\t<link>{}</link>\n\t<description>{}</description>\n\t<pubDate>{}</pubDate>\n\t<language>{}</language>\n\t<wp:wxr_version>{WXR_VERSION}</wp:wxr_version>\n\t<wp:base_site_url>{}</wp:base_site_url>\n\t<wp:base_blog_url>{}</wp:base_blog_url>\n\n\t",
        bloginfo_rss(ctx, "name"),
        bloginfo_rss(ctx, "url"),
        bloginfo_rss(ctx, "description"),
        gmdate("D, d M Y H:i:s +0000", ctx.time()),
        bloginfo_rss(ctx, "language"),
        wxr_site_url(ctx),
        bloginfo_rss(ctx, "url"),
    ));
    o.push_str(&wxr_authors_list(ctx, &post_ids)?);
    o.push_str("\n\t");
    for c in cats.values() {
        let parent = if c.parent != 0 { cats.get(&c.parent).map(|p| p.slug.clone()).unwrap_or_default() } else { String::new() };
        o.push_str(&format!(
            "\t<wp:category>\n\t\t<wp:term_id>{}</wp:term_id>\n\t\t<wp:category_nicename>{}</wp:category_nicename>\n\t\t<wp:category_parent>{}</wp:category_parent>\n\t\t{}{}{}\t</wp:category>\n\t",
            c.term_id,
            wxr_cdata(&c.slug),
            wxr_cdata(&parent),
            named("cat_name", "", &c.name),
            named("category_description", "", &c.description),
            wxr_term_meta(ctx, c.term_id)?
        ));
    }
    o.push('\t');
    for t in &tags {
        o.push_str(&format!(
            "\t<wp:tag>\n\t\t<wp:term_id>{}</wp:term_id>\n\t\t<wp:tag_slug>{}</wp:tag_slug>\n\t\t{}{}{}\t</wp:tag>\n\t",
            t.term_id,
            wxr_cdata(&t.slug),
            named("tag_name", "", &t.name),
            named("tag_description", "", &t.description),
            wxr_term_meta(ctx, t.term_id)?
        ));
    }
    o.push('\t');
    for t in terms.values() {
        let parent = if t.parent != 0 { terms.get(&t.parent).map(|p| p.slug.clone()).unwrap_or_default() } else { String::new() };
        o.push_str(&format!(
            "\t<wp:term>\n\t\t<wp:term_id>{}</wp:term_id>\n\t\t<wp:term_taxonomy>{}</wp:term_taxonomy>\n\t\t<wp:term_slug>{}</wp:term_slug>\n\t\t<wp:term_parent>{}</wp:term_parent>\n\t\t{}{}{}\t</wp:term>\n\t",
            t.term_id,
            wxr_cdata(&t.taxonomy),
            wxr_cdata(&t.slug),
            wxr_cdata(&parent),
            named("term_name", "", &t.name),
            named("term_description", "\t\t", &t.description),
            wxr_term_meta(ctx, t.term_id)?
        ));
    }
    o.push('\t');
    if content == "all" {
        o.push_str(&wxr_nav_menu_terms(ctx));
    }
    o.push_str("\n\t");
    o.push_str(&ctx.capture(|| do_action(ctx, "rss2_head", &[])));
    o.push_str("\n\t");
    let skip_postmeta = |key: &str, meta: &rf_core::db::DbRow| {
        // `wxr_filter_postmeta()` is hooked for the duration of the export.
        let v = if key == "_edit_lock" { json!(true) } else { json!(false) };
        truthy(&apply_filters(ctx, "wxr_export_skip_postmeta", v, &[json!(key), meta.to_value()]))
    };
    for chunk in post_ids.chunks(20) {
        let inl = chunk.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
        for row in db.get_results(&format!("SELECT * FROM {posts_t} WHERE ID IN ({inl})"), ())? {
            let post = rf_models::types::Post::from_row(&row);
            o.push_str(&wxr_item(ctx, &post, &skip_postmeta)?);
        }
    }
    o.push_str("</channel>\n</rss>\n\t");

    let mut r = Response::text(o, &format!("text/xml; charset={}", opt(ctx, "blog_charset")));
    r.set_header("Content-Description", "File Transfer");
    r.set_header("Content-Disposition", &format!("attachment; filename={filename}"));
    Ok(r)
}

const WXR_HEADER_COMMENT: &str = "<!-- This is a WordPress eXtended RSS file generated by WordPress as an export of your site. -->\n<!-- It contains information about your site's posts, pages, comments, categories, and other content. -->\n<!-- You may use this file to transfer that content from one site to another. -->\n<!-- This file is not intended to serve as a complete backup of your site. -->\n\n<!-- To import this information into a WordPress site follow these steps: -->\n<!-- 1. Log in to that site as an administrator. -->\n<!-- 2. Go to Tools: Import in the WordPress admin panel. -->\n<!-- 3. Install the \"WordPress\" importer from the list. -->\n<!-- 4. Activate & Run Importer. -->\n<!-- 5. Upload this file using the form provided on that page. -->\n<!-- 6. You will first be asked to map the authors in this export file to users -->\n<!--    on the site. For each author, you may choose to map to an -->\n<!--    existing user on the site or to create a new user. -->\n<!-- 7. WordPress will then import each of the posts, pages, comments, categories, etc. -->\n<!--    contained in this file into your site. -->\n\n";

/// One `<item>` of the export loop.
fn wxr_item(ctx: &Ctx, post: &rf_models::types::Post, skip_postmeta: &dyn Fn(&str, &rf_core::db::DbRow) -> bool) -> RfResult<String> {
    let db = ctx.db();
    let title = wxr_cdata(&apply_filters_str(ctx, "the_title_export", post.post_title.clone(), &[]));
    let content = wxr_cdata(&apply_filters_str(ctx, "the_content_export", post.post_content.clone(), &[]));
    let excerpt = wxr_cdata(&apply_filters_str(ctx, "the_excerpt_export", post.post_excerpt.clone(), &[]));
    let sticky = u8::from(rf_models::posts::is_sticky(ctx, post.id));
    let link = esc_url(ctx, &apply_filters_str(ctx, "the_permalink_rss", crate::links::get_permalink(ctx, post.id), &[]));
    let gmt = if post.post_date_gmt.is_empty() || post.post_date_gmt == "0000-00-00 00:00:00" {
        None
    } else {
        let v = apply_filters(ctx, "get_post_time", json!(post.post_date_gmt), &[json!("Y-m-d H:i:s"), json!(true)]);
        truthy(&v).then(|| to_php_string(&v))
    };
    let pub_date = gmt.and_then(|d| rf_l10n::mysql2date(ctx, "D, d M Y H:i:s +0000", &d, false)).unwrap_or_default();
    let login = rf_models::users::get_userdata(ctx, post.post_author)?.map(|u| u.user_login).unwrap_or_default();
    let login = apply_filters_str(ctx, "get_the_author_login", login, &[json!(post.post_author), json!(false)]);
    let guid = apply_filters_str(ctx, "get_the_guid", post.guid.clone(), &[json!(post.id)]);
    let guid = apply_filters_str(ctx, "the_guid", guid, &[json!(post.id)]);
    let mut o = format!(
        "\t<item>\n\t\t<title>{title}</title>\n\t\t<link>{link}</link>\n\t\t<pubDate>{pub_date}</pubDate>\n\t\t<dc:creator>{}</dc:creator>\n\t\t<guid isPermaLink=\"false\">{guid}</guid>\n\t\t<description></description>\n\t\t<content:encoded>{content}</content:encoded>\n\t\t<excerpt:encoded>{excerpt}</excerpt:encoded>\n\t\t<wp:post_id>{}</wp:post_id>\n\t\t<wp:post_date>{}</wp:post_date>\n\t\t<wp:post_date_gmt>{}</wp:post_date_gmt>\n\t\t<wp:post_modified>{}</wp:post_modified>\n\t\t<wp:post_modified_gmt>{}</wp:post_modified_gmt>\n\t\t<wp:comment_status>{}</wp:comment_status>\n\t\t<wp:ping_status>{}</wp:ping_status>\n\t\t<wp:post_name>{}</wp:post_name>\n\t\t<wp:status>{}</wp:status>\n\t\t<wp:post_parent>{}</wp:post_parent>\n\t\t<wp:menu_order>{}</wp:menu_order>\n\t\t<wp:post_type>{}</wp:post_type>\n\t\t<wp:post_password>{}</wp:post_password>\n\t\t<wp:is_sticky>{sticky}</wp:is_sticky>\n\t\t\t\t",
        wxr_cdata(&login),
        post.id,
        wxr_cdata(&post.post_date),
        wxr_cdata(&post.post_date_gmt),
        wxr_cdata(&post.post_modified),
        wxr_cdata(&post.post_modified_gmt),
        wxr_cdata(&post.comment_status),
        wxr_cdata(&post.ping_status),
        wxr_cdata(&post.post_name),
        wxr_cdata(&post.post_status),
        post.post_parent,
        post.menu_order,
        wxr_cdata(&post.post_type),
        wxr_cdata(&post.post_password),
    );
    if post.post_type == "attachment" {
        let url = rf_models::attachments::wp_get_attachment_url(ctx, post.id)?.unwrap_or_default();
        o.push_str(&format!("\t\t<wp:attachment_url>{}</wp:attachment_url>\n\t", wxr_cdata(&url)));
    }
    o.push_str("\t\t\t\t");
    o.push_str(&wxr_post_taxonomy(ctx, post));
    o.push_str("\t\t\t\t");
    for meta in db.get_results(&format!("SELECT * FROM {} WHERE post_id = ?", db.postmeta()), (post.id,))? {
        if skip_postmeta(meta.s("meta_key"), &meta) {
            continue;
        }
        o.push_str(&format!(
            "\t\t<wp:postmeta>\n\t\t<wp:meta_key>{}</wp:meta_key>\n\t\t<wp:meta_value>{}</wp:meta_value>\n\t\t</wp:postmeta>\n\t\t\t\t\t",
            wxr_cdata(meta.s("meta_key")),
            wxr_cdata(meta.s("meta_value"))
        ));
    }
    let rows = db.get_results(&format!("SELECT * FROM {} WHERE comment_post_ID = ? AND comment_approved <> 'spam'", db.comments()), (post.id,))?;
    for row in rows {
        let c = rf_models::types::Comment::from_row(&row);
        o.push_str(&format!(
            "\t\t<wp:comment>\n\t\t\t<wp:comment_id>{}</wp:comment_id>\n\t\t\t<wp:comment_author>{}</wp:comment_author>\n\t\t\t<wp:comment_author_email>{}</wp:comment_author_email>\n\t\t\t<wp:comment_author_url>{}</wp:comment_author_url>\n\t\t\t<wp:comment_author_IP>{}</wp:comment_author_IP>\n\t\t\t<wp:comment_date>{}</wp:comment_date>\n\t\t\t<wp:comment_date_gmt>{}</wp:comment_date_gmt>\n\t\t\t<wp:comment_content>{}</wp:comment_content>\n\t\t\t<wp:comment_approved>{}</wp:comment_approved>\n\t\t\t<wp:comment_type>{}</wp:comment_type>\n\t\t\t<wp:comment_parent>{}</wp:comment_parent>\n\t\t\t<wp:comment_user_id>{}</wp:comment_user_id>\n\t\t\t\t\t",
            c.comment_id,
            wxr_cdata(&c.comment_author),
            wxr_cdata(&c.comment_author_email),
            rf_formatting::escape::sanitize_url(ctx, &c.comment_author_url, None),
            wxr_cdata(&c.comment_author_ip),
            wxr_cdata(&c.comment_date),
            wxr_cdata(&c.comment_date_gmt),
            wxr_cdata(&c.comment_content),
            wxr_cdata(&c.comment_approved),
            wxr_cdata(&c.comment_type),
            c.comment_parent,
            c.user_id
        ));
        for meta in db.get_results(&format!("SELECT * FROM {} WHERE comment_id = ?", db.commentmeta()), (c.comment_id,))? {
            if truthy(&apply_filters(ctx, "wxr_export_skip_commentmeta", json!(false), &[json!(meta.s("meta_key")), meta.to_value()])) {
                continue;
            }
            o.push_str(&format!(
                "\t<wp:commentmeta>\n\t<wp:meta_key>{}</wp:meta_key>\n\t\t\t<wp:meta_value>{}</wp:meta_value>\n\t\t\t</wp:commentmeta>\n\t\t\t\t\t",
                wxr_cdata(meta.s("meta_key")),
                wxr_cdata(meta.s("meta_value"))
            ));
        }
        o.push_str("\t\t</wp:comment>\n\t\t\t");
    }
    o.push_str("\t\t</item>\n\t\t\t\t");
    Ok(o)
}

/// `esc_sql()` for a string literal.
fn esc_sql(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

/// `rss2_head` default callback: `the_generator( 'rss2' )` (default-filters.php). Registered
/// by rf-admin under the id `the_generator` until a feed crate owns it.
pub fn rss2_head_generator(ctx: &Ctx) {
    the_generator(ctx, "rss2");
}
