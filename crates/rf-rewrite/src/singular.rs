//! A minimal singular `WP_Query` (the part of `WP_Query::parse_query()` / `get_posts()` that
//! decides whether a query is singular and which post it returns), used by
//! `url_to_postid()` when no [`crate::query::RewriteBridges::singular_query`] is installed.

use rf_core::php::{absint, intval, to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value};

fn qs(vars: &Map<String, Value>, k: &str) -> String {
    match vars.get(k) {
        Some(v) if crate::util::is_scalar(v) => to_php_string(v),
        _ => String::new(),
    }
}

fn esc(s: &str) -> String {
    rf_models::posts::esc_sql(s)
}

/// `( new WP_Query( $vars ) )`: returns the ID of `$query->post` when the query is singular
/// and found a post the current user may see (`url_to_postid()`'s final step).
pub fn resolve_singular(ctx: &Ctx, vars: &Map<String, Value>) -> RfResult<Option<u64>> {
    let posts_t = ctx.db().posts();
    let mut name = qs(vars, "name").trim().to_string();
    let mut pagename = qs(vars, "pagename").trim().to_string();
    let p = intval(&qs(vars, "p"));
    if p < 0 {
        return Ok(None);
    }
    let mut p = p as u64;
    let page_id = absint(&Value::String(qs(vars, "page_id")));
    let mut attachment = qs(vars, "attachment");
    let subpost = qs(vars, "subpost");
    if !subpost.is_empty() {
        attachment = subpost;
    }
    let mut attachment_id_s = qs(vars, "attachment_id");
    let subpost_id = qs(vars, "subpost_id");
    if !subpost_id.is_empty() {
        attachment_id_s = subpost_id;
    }
    let attachment_id = absint(&Value::String(attachment_id_s));
    let mut post_type = qs(vars, "post_type");
    if !post_type.is_empty() {
        post_type = rf_formatting::sanitize::sanitize_key(ctx, &post_type);
    }

    let (mut is_single, mut is_page, mut is_attachment) = (false, false, false);
    if !attachment.is_empty() || attachment_id > 0 {
        is_single = true;
        is_attachment = true;
    } else if !name.is_empty() || p > 0 {
        is_single = true;
    } else if !pagename.is_empty() || page_id > 0 {
        is_page = true;
    }
    let show_on_front = rf_core::options::get_option_str(ctx, "show_on_front");
    let page_for_posts = rf_core::options::get_option_str(ctx, "page_for_posts");
    let pfp = intval(&page_for_posts);

    // parse_query(): the queried page of a pagename request.
    let mut queried_object_id: Option<u64> = None;
    if !pagename.is_empty() {
        let found = if !post_type.is_empty() {
            rf_models::posts::get_page_by_path(ctx, &pagename, &[post_type.as_str()])?
        } else {
            rf_models::posts::get_page_by_path(ctx, &pagename, &["page"])?
        };
        if let Some(found) = found {
            queried_object_id = Some(found.id);
            if found.post_type == "attachment" && found.post_parent == 0 {
                is_single = true;
                is_attachment = true;
            }
        }
        if show_on_front == "page" && queried_object_id.is_some_and(|id| id as i64 == pfp) {
            return Ok(None); // is_home / is_posts_page
        }
    }
    if page_id > 0 && show_on_front == "page" && pfp == page_id as i64 {
        return Ok(None);
    }
    if !(is_single || is_page || is_attachment) {
        return Ok(None);
    }

    let mut wh = String::new();
    // Date parameters.
    let m: String = qs(vars, "m").chars().filter(|c| c.is_ascii_digit()).collect();
    if !m.is_empty() {
        wh.push_str(&format!(" AND YEAR({posts_t}.post_date)={}", intval(m.get(0..4).unwrap_or(&m))));
        let parts = [(4, "MONTH"), (6, "DAYOFMONTH"), (8, "HOUR"), (10, "MINUTE"), (12, "SECOND")];
        for (i, (start, f)) in parts.iter().enumerate() {
            if m.len() > 5 + 2 * i {
                let seg = m.get(*start..(*start + 2).min(m.len())).unwrap_or("");
                wh.push_str(&format!(" AND {f}({posts_t}.post_date)={:02}", intval(seg)));
            }
        }
    }
    let date_parts = [
        ("year", "YEAR"),
        ("monthnum", "MONTH"),
        ("day", "DAYOFMONTH"),
        ("hour", "HOUR"),
        ("minute", "MINUTE"),
        ("second", "SECOND"),
    ];
    for (k, f) in date_parts {
        let v = qs(vars, k);
        let present = if matches!(k, "hour" | "minute" | "second") { !v.is_empty() } else { absint(&Value::String(v.clone())) > 0 };
        if present {
            wh.push_str(&format!(" AND {f}({posts_t}.post_date)={}", absint(&Value::String(v))));
        }
    }
    let w = absint(&Value::String(qs(vars, "w")));
    if w > 0 {
        let sow = intval(&rf_core::options::get_option_str(ctx, "start_of_week"));
        let mode = if sow == 1 { 1 } else { 0 };
        wh.push_str(&format!(" AND WEEK({posts_t}.post_date, {mode})={w}"));
    }

    // Post type query var → name / pagename.
    if !post_type.is_empty() && post_type != "any"
        && let Some(pto) = rf_models::post_types::get_post_type_object(ctx, &post_type)
            && truthy(&pto.query_var) {
                let v = qs(vars, &to_php_string(&pto.query_var));
                if truthy(&Value::String(v.clone())) {
                    if !pto.hierarchical {
                        name = v;
                    } else {
                        pagename = v;
                        name = String::new();
                    }
                }
            }

    let title = qs(vars, "title").trim().to_string();
    if !title.is_empty() {
        wh.push_str(&format!(" AND {posts_t}.post_title = '{}'", esc(&title)));
    }

    let mut pt_where_type: Option<String> = None;
    if !name.is_empty() {
        let n = rf_models::posts::formatting::sanitize_title_for_query(ctx, &name);
        wh.push_str(&format!(" AND {posts_t}.post_name = '{}'", esc(&n)));
    } else if !pagename.is_empty() {
        let reqpage = match queried_object_id {
            Some(id) => id,
            None => {
                let found = if !post_type.is_empty() && post_type != "page" {
                    let mut f = None;
                    for t in [post_type.as_str()] {
                        if rf_models::post_types::get_post_type_object(ctx, t).is_some_and(|o| o.hierarchical) {
                            f = rf_models::posts::get_page_by_path(ctx, &pagename, &[t])?;
                            if f.is_some() {
                                break;
                            }
                        }
                    }
                    f
                } else {
                    rf_models::posts::get_page_by_path(ctx, &pagename, &["page"])?
                };
                found.map(|f| f.id).unwrap_or(0)
            }
        };
        if show_on_front != "page" || pfp == 0 || reqpage as i64 != pfp {
            wh.push_str(&format!(" AND ({posts_t}.ID = '{reqpage}')"));
            if let Some(obj) = rf_models::posts::get_post(ctx, reqpage)?
                && obj.post_type == "attachment" {
                    is_attachment = true;
                    pt_where_type = Some("attachment".into());
                    is_page = true;
                    p = reqpage;
                }
        }
    } else if !attachment.is_empty() {
        let a = rf_models::posts::formatting::sanitize_title_for_query(ctx, &rf_formatting::url::wp_basename(&attachment, ""));
        wh.push_str(&format!(" AND {posts_t}.post_name = '{}'", esc(&a)));
    }
    if attachment_id > 0 {
        p = attachment_id;
    }
    if p > 0 {
        wh.push_str(&format!(" AND {posts_t}.ID = {p}"));
    }
    if page_id > 0 && (show_on_front != "page" || pfp != page_id as i64) {
        wh = format!(" AND {posts_t}.ID = {page_id}");
    }

    // author_name.
    let author_name = qs(vars, "author_name");
    if !author_name.is_empty() {
        let an = author_name.trim_end_matches('/');
        let an = an.rsplit('/').next().unwrap_or("").to_string();
        let an = rf_models::posts::formatting::sanitize_title_for_query(ctx, &an);
        let uid = rf_models::users::get_user_by(ctx, "slug", &an)?.map(|u| u.id).unwrap_or(0);
        wh.push_str(&format!(" AND ({posts_t}.post_author = {uid})"));
    }
    let author = qs(vars, "author");
    let author: String = author.chars().filter(|c| c.is_ascii_digit() || *c == ',' || *c == '-').collect();
    if !author.is_empty() && author != "0" {
        let ids: Vec<i64> = author.split(',').map(intval).filter(|i| *i > 0).collect();
        if !ids.is_empty() {
            let list: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
            wh.push_str(&format!(" AND {posts_t}.post_author IN ({})", list.join(",")));
        }
    }

    let effective_type = if let Some(t) = pt_where_type {
        t
    } else if post_type == "any" {
        String::from("any")
    } else if !post_type.is_empty() {
        post_type.clone()
    } else if is_attachment {
        "attachment".into()
    } else if is_page {
        "page".into()
    } else {
        "post".into()
    };
    if effective_type == "any" {
        let types = rf_models::post_types::get_post_types(ctx, &serde_json::json!({"exclude_from_search": false}), "and");
        if types.is_empty() {
            return Ok(None);
        }
        let list: Vec<String> = types.iter().map(|t| format!("'{}'", esc(t))).collect();
        wh.push_str(&format!(" AND {posts_t}.post_type IN ({})", list.join(", ")));
    } else {
        wh.push_str(&format!(" AND {posts_t}.post_type = '{}'", esc(&effective_type)));
    }

    // Explicit post_status.
    let q_status: Vec<String> = {
        let s = qs(vars, "post_status");
        s.split(',').filter(|x| !x.is_empty()).map(|x| x.to_string()).collect()
    };
    if !q_status.is_empty() {
        let list: Vec<String> = q_status.iter().map(|t| format!("{posts_t}.post_status = '{}'", esc(t))).collect();
        wh.push_str(&format!(" AND ({})", list.join(" OR ")));
    }

    let sql = format!("SELECT {posts_t}.ID FROM {posts_t} WHERE 1=1 {wh} ORDER BY {posts_t}.post_date DESC LIMIT 0, 10");
    let Some(id) = ctx.db().get_var(&sql, ())? else { return Ok(None) };
    let id: u64 = id.parse().unwrap_or(0);
    let Some(post) = rf_models::posts::get_post(ctx, id)? else { return Ok(None) };

    // Status checks of WP_Query::get_posts() for singular queries.
    let status = rf_models::posts::get_post_status_of(ctx, &post)?;
    if !q_status.contains(&status) {
        match rf_models::post_types::get_post_status_object(ctx, &status) {
            Some(so) if !so.public => {
                if !ctx.is_user_logged_in() {
                    return Ok(None);
                }
                let allowed = if so.protected {
                    rf_models::capabilities::current_user_can(ctx, "edit_post", &[Value::from(post.id)])
                } else if so.private {
                    rf_models::capabilities::current_user_can(ctx, "read_post", &[Value::from(post.id)])
                } else {
                    false
                };
                if !allowed {
                    return Ok(None);
                }
            }
            None
                if !rf_models::capabilities::current_user_can(ctx, "edit_post", &[Value::from(post.id)]) => {
                    return Ok(None);
                }
            _ => {}
        }
    }
    Ok(Some(post.id))
}
