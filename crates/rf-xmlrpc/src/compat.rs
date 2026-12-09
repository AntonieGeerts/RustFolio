//! Local ports of the WordPress functions the XML-RPC server needs that no wave-1 crate
//! provides (and that are small enough not to warrant a bridge): `get_the_title()`,
//! `url_to_postid()` (plain permalinks), `get_comment_link()`, `get_default_post_to_edit()`,
//! `wp_insert_category()`, `has_meta()`, `get_page_template_slug()`,
//! `is_local_attachment()`, `xmlrpc_getposttitle()` & co., `wp_extract_urls()`,
//! `wp_upload_bits()`, plus PHP builtins (`strip_tags()` with allowed tags,
//! `html_entity_decode()`, `sprintf()`).

use crate::php;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::truthy;
use rf_core::{Ctx, RfResult, Value, WpError};
use rf_models::{Comment, Post};
use serde_json::json;

/// `__( $text )` in the default text domain.
pub fn t(ctx: &Ctx, text: &str) -> String {
    rf_l10n::__(ctx, text, "default")
}

/// A `WP_Error` as a hook value.
pub fn wp_error_value(e: &WpError) -> Value {
    rf_auth::users::wp_error_to_value(e)
}

/// PHP `sprintf()` for `%s` / `%d` / `%n$s` / `%%` with string arguments.
pub fn sprintf(format: &str, args: &[&str]) -> String {
    let b = format.as_bytes();
    let mut out = String::with_capacity(format.len() + 16);
    let mut i = 0;
    let mut next = 0usize;
    let mut lit_start = 0;
    while i < b.len() {
        if b[i] != b'%' {
            i += 1;
            continue;
        }
        out.push_str(&format[lit_start..i]);
        let mut j = i + 1;
        if j < b.len() && b[j] == b'%' {
            out.push('%');
            i = j + 1;
            lit_start = i;
            continue;
        }
        let mut argnum: Option<usize> = None;
        let ds = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j < b.len() && b[j] == b'$' && j > ds {
            argnum = format[ds..j]
                .parse::<usize>()
                .ok()
                .map(|n| n.saturating_sub(1));
            j += 1;
        } else {
            j = ds;
        }
        if j < b.len() && (b[j] == b's' || b[j] == b'd') {
            let idx = argnum.unwrap_or_else(|| {
                let n = next;
                next += 1;
                n
            });
            let a = args.get(idx).copied().unwrap_or("");
            if b[j] == b'd' {
                out.push_str(&php::int_cast_str(a).to_string());
            } else {
                out.push_str(a);
            }
            i = j + 1;
        } else {
            out.push('%');
            i += 1;
        }
        lit_start = i;
    }
    out.push_str(&format[lit_start..]);
    out
}

/// `get_bloginfo( $show )` (raw, no display filter) for the keys used here.
pub fn get_bloginfo(ctx: &Ctx, show: &str) -> String {
    rf_core::bloginfo::get_bloginfo(ctx, show, "raw")
}

/// `get_bloginfo_rss( $show )` + the `bloginfo_rss` filter (what `bloginfo_rss()` echoes).
pub fn bloginfo_rss(ctx: &Ctx, show: &str) -> String {
    let mut info = get_bloginfo(ctx, show);
    let is_url = matches!(
        show,
        "url"
            | "directory"
            | "stylesheet_url"
            | "stylesheet_directory"
            | "template_directory"
            | "template_url"
            | "pingback_url"
            | "rss2_url"
            | "home"
            | "siteurl"
            | "wpurl"
    );
    info = if is_url {
        apply_filters_str(ctx, "bloginfo_url", info, &[json!(show)])
    } else {
        apply_filters_str(ctx, "bloginfo", info, &[json!(show)])
    };
    let info = rf_formatting::texturize::convert_chars(&info);
    let info = apply_filters_str(ctx, "get_bloginfo_rss", info, &[json!(show)]);
    apply_filters_str(ctx, "bloginfo_rss", info, &[json!(show)])
}

/// `get_the_title( $post )` (post-template.php) — front-end context (`is_admin()` false).
pub fn get_the_title(ctx: &Ctx, post_id: u64) -> String {
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten();
    let mut title = post
        .as_ref()
        .map(|p| p.post_title.clone())
        .unwrap_or_default();
    let id = post.as_ref().map(|p| p.id).unwrap_or(0);
    if !ctx.is_admin()
        && let Some(p) = &post
    {
        if !p.post_password.is_empty() {
            let prepend = t(ctx, "Protected: %s");
            let fmt = apply_filters_str(ctx, "protected_title_format", prepend, &[p.to_value()]);
            title = sprintf(&fmt, &[&title]);
        } else if p.post_status == "private" {
            let prepend = t(ctx, "Private: %s");
            let fmt = apply_filters_str(ctx, "private_title_format", prepend, &[p.to_value()]);
            title = sprintf(&fmt, &[&title]);
        }
    }
    apply_filters_str(ctx, "the_title", title, &[json!(id)])
}

fn url_host(url: &str) -> String {
    rf_formatting::url::parse_url(url)
        .and_then(|p| p.host)
        .map(|h| h.replace("www.", ""))
        .unwrap_or_default()
}

/// `url_to_postid( $url )` without rewrite rules (plain permalinks): `?p=N`,
/// `?page_id=N`, `?attachment_id=N` and the static front page; 0 otherwise.
pub fn url_to_postid_plain(ctx: &Ctx, url: &str) -> u64 {
    static ID_RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"[?&](p|page_id|attachment_id)=(\d+)").expect("regex"));
    let url = apply_filters_str(ctx, "url_to_postid", url, &[]);
    let url_host = url_host(&url);
    let home = rf_core::links::home_url(ctx, "");
    let home_host = url_host_of(&home);
    if !url_host.is_empty() && url_host != home_host {
        return 0;
    }
    if let Some(c) = ID_RE.captures(&url) {
        let id = php::int_cast_str(&c[2]).unsigned_abs();
        if id != 0 {
            return id;
        }
    }
    let mut u = url.split('#').next().unwrap_or("").to_string();
    u = u.split('?').next().unwrap_or("").to_string();
    let scheme = rf_formatting::url::parse_url(&home).and_then(|p| p.scheme);
    u = rf_core::links::set_url_scheme(ctx, &u, scheme.as_deref());
    if home.contains("://www.") && !u.contains("://www.") {
        u = u.replacen("://", "://www.", 1);
    }
    if !home.contains("://www.") {
        u = u.replace("://www.", "://");
    }
    if u.trim_matches('/') == home && get_option_str(ctx, "show_on_front") == "page" {
        let pof = php::int_cast(&get_option(ctx, "page_on_front"));
        if pof > 0
            && rf_models::posts::get_post(ctx, pof as u64)
                .ok()
                .flatten()
                .is_some()
        {
            return pof as u64;
        }
    }
    // With rewrite rules the remaining matching needs WP_Rewrite (rf-rewrite bridge).
    0
}

fn url_host_of(url: &str) -> String {
    url_host(url)
}

/// `user_trailingslashit( $url, $type )`.
pub fn user_trailingslashit(ctx: &Ctx, url: &str, kind: &str) -> String {
    let ps = get_option_str(ctx, "permalink_structure");
    let url = if ps.ends_with('/') {
        rf_core::util::trailingslashit(url)
    } else {
        rf_core::util::untrailingslashit(url)
    };
    apply_filters_str(ctx, "user_trailingslashit", url, &[json!(kind)])
}

/// `get_comment_link( $comment )` with default arguments.
pub fn get_comment_link_fallback(ctx: &Ctx, comment: &Comment) -> String {
    let mut link =
        crate::bridges::get_permalink_id(ctx, comment.comment_post_id).unwrap_or_default();
    let page_comments = truthy(&get_option(ctx, "page_comments"));
    let mut per_page = Value::from("");
    let mut page = Value::from("");
    if page_comments {
        per_page = get_option(ctx, "comments_per_page");
    }
    if !truthy(&per_page) {
        per_page = json!(0);
        page = json!(0);
    }
    let args = json!({"type": "all", "page": page.clone(), "per_page": per_page.clone(), "max_depth": "", "cpage": null});
    let mut cpage = page.clone();
    if cpage.as_str() == Some("") {
        let p = rf_models::comments::get_page_of_comment(ctx, comment.comment_id, &args)
            .ok()
            .flatten();
        cpage = p.map(Value::from).unwrap_or(Value::Bool(false));
    }
    if get_option_str(ctx, "default_comments_page") == "oldest" && cpage == json!(1) {
        cpage = Value::from("");
    }
    let using_permalinks = !get_option_str(ctx, "permalink_structure").is_empty();
    if truthy(&cpage) && page_comments {
        if using_permalinks {
            link = format!(
                "{}comment-page-{}",
                rf_core::util::trailingslashit(&link),
                php::to_str(&cpage)
            );
        } else {
            link = rf_core::util::add_query_arg(&[("cpage", Some(&php::to_str(&cpage)))], &link);
        }
    }
    if using_permalinks {
        link = user_trailingslashit(ctx, &link, "comment");
    }
    link = format!("{link}#comment-{}", comment.comment_id);
    apply_filters_str(
        ctx,
        "get_comment_link",
        link,
        &[rf_models::comments::comment_to_value(comment), args, cpage],
    )
}

/// `get_page_template_slug( $post )`: '' for the default template, `None` for no post.
pub fn get_page_template_slug(ctx: &Ctx, post_id: u64) -> Option<String> {
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten()?;
    let tpl = rf_models::meta::get_post_meta(ctx, post.id, "_wp_page_template", true)
        .unwrap_or(Value::from(""));
    let tpl = php::to_str(&tpl);
    if tpl.is_empty() || tpl == "default" {
        return Some(String::new());
    }
    Some(tpl)
}

/// One `has_meta()` row.
#[derive(Debug, Clone, PartialEq)]
pub struct MetaEntry {
    pub meta_key: String,
    pub meta_value: String,
    pub meta_id: String,
    pub post_id: String,
}

/// `has_meta( $post_id )` (wp-admin/includes/post.php): raw rows ordered by key and id.
pub fn has_meta(ctx: &Ctx, post_id: u64) -> RfResult<Vec<MetaEntry>> {
    let sql = format!(
        "SELECT meta_key, meta_value, meta_id, post_id\n\t\t\tFROM {} WHERE post_id = ?\n\t\t\tORDER BY meta_key,meta_id",
        ctx.db().postmeta()
    );
    Ok(ctx
        .db()
        .get_results(&sql, (post_id,))?
        .iter()
        .map(|r| MetaEntry {
            meta_key: r.s("meta_key").to_string(),
            meta_value: r.s("meta_value").to_string(),
            meta_id: r.s("meta_id").to_string(),
            post_id: r.s("post_id").to_string(),
        })
        .collect())
}

/// `get_default_post_to_edit( $post_type, true )` (wp-admin/includes/post.php, rf-models):
/// creates the auto-draft and returns its ID; `wp_die()` when the insert fails.
pub fn get_default_post_to_edit(ctx: &Ctx, post_type: &str) -> RfResult<u64> {
    match rf_models::posts::get_default_post_to_edit(ctx, post_type, true)? {
        Ok(p) => Ok(p.post.id),
        Err(e) => Err(rf_auth::wp_die(ctx, e.get_error_message().to_string(), "", rf_auth::DieArgs::default())),
    }
}

/// `wp_insert_category( $catarr, $wp_error )` (wp-admin/includes/taxonomy.php).
pub fn wp_insert_category(
    ctx: &Ctx,
    catarr: &Value,
    wp_error: bool,
) -> RfResult<Result<u64, WpError>> {
    let defaults = json!({
        "cat_ID": 0, "taxonomy": "category", "cat_name": "", "category_description": "",
        "category_nicename": "", "category_parent": "",
    });
    let catarr = rf_core::util::wp_parse_args(catarr, &defaults);
    let name = php::to_str(&catarr["cat_name"]);
    if php::php_trim(&name).is_empty() {
        return Ok(if wp_error {
            Err(WpError::new(
                "cat_name",
                t(ctx, "You did not enter a category name."),
            ))
        } else {
            Ok(0)
        });
    }
    let cat_id = php::int_cast(&catarr["cat_ID"]);
    let update = cat_id != 0;
    let taxonomy = php::to_str(&catarr["taxonomy"]);
    let description = php::to_str(&catarr["category_description"]);
    let slug = php::to_str(&catarr["category_nicename"]);
    let mut parent = php::int_cast(&catarr["category_parent"]);
    if parent < 0 {
        parent = 0;
    }
    if parent == 0
        || rf_models::terms::term_exists(ctx, &json!(parent), &taxonomy, None)?.is_none()
        || (cat_id != 0
            && rf_models::terms::term_is_ancestor_of(ctx, cat_id as u64, parent as u64, &taxonomy)?)
    {
        parent = 0;
    }
    // rf-models' term API takes slashed input like PHP's (it calls `wp_unslash()`), and
    // the XML-RPC caller's data is slashed by `wp_xmlrpc_server::escape()` in PHP.
    let args = json!({"name": php::wp_slash(&name), "slug": php::wp_slash(&slug), "parent": parent, "description": php::wp_slash(&description)});
    let r = if update {
        rf_models::terms::wp_update_term(ctx, cat_id as u64, &taxonomy, &args)?
    } else {
        rf_models::terms::wp_insert_term(ctx, &php::wp_slash(&name), &taxonomy, &args)?
    };
    Ok(match r {
        Ok((term_id, _)) => Ok(term_id),
        Err(e) => {
            if wp_error {
                Err(e)
            } else {
                Ok(0)
            }
        }
    })
}

/// `xmlrpc_getposttitle( $content )` (`$post_default_title` is '' in xmlrpc.php).
pub fn xmlrpc_getposttitle(content: &str) -> String {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?is)<title>(.+?)</title>").expect("regex"));
    RE.captures(content)
        .map(|c| c[1].to_string())
        .unwrap_or_default()
}

/// `xmlrpc_getpostcategory( $content )` (`None` = the undefined `$post_default_category`).
pub fn xmlrpc_getpostcategory(content: &str) -> Option<Vec<String>> {
    static RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?is)<category>(.+?)</category>").expect("regex"));
    RE.captures(content).map(|c| {
        c[1].trim_matches(',')
            .split(',')
            .map(str::to_string)
            .collect()
    })
}

/// `xmlrpc_removepostdata( $content )`.
pub fn xmlrpc_removepostdata(content: &str) -> String {
    static T: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?si)<title>(.+?)</title>").expect("regex"));
    static C: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?si)<category>(.+?)</category>").expect("regex"));
    let s = T.replace_all(content, "");
    let s = C.replace_all(&s, "");
    php::php_trim(&s).to_string()
}

/// `wp_extract_urls( $content )`.
pub fn wp_extract_urls(content: &str) -> Vec<String> {
    static RE: Lazy<regex::bytes::Regex> = Lazy::new(|| {
        let url = r#"(?:(?:[\w-]+:)?//?)[^\s()<>]+[.](?:\([\w\d]+\)|(?:[^`!()\[\]{}:'".,<>\xC2\xAB\xBB\xE2\x80\x9C\x9D\x98\x99\s]|(?:[:]\d+)?/?)+)"#;
        regex::bytes::Regex::new(&format!(r#"(?-u)"({url})"|'({url})'|({url})"#)).expect("regex")
    });
    let mut out: Vec<String> = Vec::new();
    for c in RE.captures_iter(content.as_bytes()) {
        let m = c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3));
        let Some(m) = m else { continue };
        let link = String::from_utf8_lossy(m.as_bytes()).into_owned();
        let link = html_entity_decode(&link).replace(';', "");
        if !out.contains(&link) {
            out.push(link);
        }
    }
    out
}

/// PHP 8 `html_entity_decode( $s )` (`ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401`, UTF-8).
pub fn html_entity_decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut lit = 0;
    while i < b.len() {
        if b[i] != b'&' {
            i += 1;
            continue;
        }
        let Some(semi) = s[i + 1..].find(';').map(|p| i + 1 + p) else {
            break;
        };
        let ent = &s[i + 1..semi];
        let decoded: Option<String> = if let Some(num) = ent.strip_prefix('#') {
            let cp = if let Some(h) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
                if !h.is_empty() && h.bytes().all(|c| c.is_ascii_hexdigit()) {
                    u32::from_str_radix(h, 16).ok()
                } else {
                    None
                }
            } else if !num.is_empty() && num.bytes().all(|c| c.is_ascii_digit()) {
                num.parse::<u32>().ok()
            } else {
                None
            };
            cp.and_then(|cp| {
                // HTML 4.01: no surrogates, no code points above U+10FFFF.
                if (0xD800..=0xDFFF).contains(&cp) {
                    None
                } else {
                    char::from_u32(cp).map(|c| c.to_string())
                }
            })
        } else if !ent.is_empty() && ent.bytes().all(|c| c.is_ascii_alphanumeric()) {
            if ent == "apos" {
                None
            } else if rf_formatting::entities::is_html401_entity(ent) {
                rf_formatting::entities::html5_named_reference(ent).map(str::to_string)
            } else {
                None
            }
        } else {
            None
        };
        match decoded {
            Some(d) => {
                out.push_str(&s[lit..i]);
                out.push_str(&d);
                i = semi + 1;
                lit = i;
            }
            None => i += 1,
        }
    }
    out.push_str(&s[lit..]);
    out
}

/// PHP `strip_tags( $s, $allowed_tags )` (`php_strip_tags_ex()` with an allow list such as
/// `"<a>"`).
pub fn strip_tags_allow(s: &str, allow: &str) -> String {
    let allow = allow.to_ascii_lowercase();
    let has_allow = !allow.is_empty();
    let buf = s.as_bytes();
    let end = buf.len();
    let at = |i: usize| -> u8 { if i < end { buf[i] } else { 0 } };
    let is_space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c');
    let mut out: Vec<u8> = Vec::with_capacity(end);
    let mut tbuf: Vec<u8> = Vec::new();
    let mut p = 0usize;
    let mut depth: i32 = 0;
    let mut in_q: u8 = 0;
    let mut state = 0u8;
    let mut lc: u8 = 0;
    let mut br: i32 = 0;
    let mut is_xml = false;
    while p < end {
        let c = buf[p];
        match state {
            0 => match c {
                0 => {}
                b'<' => {
                    if in_q != 0 {
                    } else if is_space(at(p + 1)) && !has_allow {
                        out.push(c);
                    } else {
                        lc = b'<';
                        state = 1;
                        if has_allow {
                            tbuf.clear();
                            tbuf.push(b'<');
                        }
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q == 0 {
                        out.push(c);
                    }
                }
                _ => out.push(c),
            },
            1 => match c {
                0 => {}
                b'<' => {
                    if in_q != 0 {
                    } else if is_space(at(p + 1)) && !has_allow {
                        if has_allow {
                            tbuf.push(c);
                        }
                    } else {
                        depth += 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else {
                        lc = b'>';
                        if is_xml && p >= 1 && buf[p - 1] == b'-' {
                            // stay in state 1
                        } else {
                            in_q = 0;
                            state = 0;
                            is_xml = false;
                            if has_allow {
                                tbuf.push(b'>');
                                if php_tag_find(&tbuf, allow.as_bytes()) {
                                    out.extend_from_slice(&tbuf);
                                }
                                tbuf.clear();
                            }
                        }
                    }
                }
                b'"' | b'\'' => {
                    if p != 0 && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                    if has_allow {
                        tbuf.push(c);
                    }
                }
                b'!' => {
                    if p >= 1 && buf[p - 1] == b'<' {
                        state = 3;
                        lc = c;
                    } else if has_allow {
                        tbuf.push(c);
                    }
                }
                b'?' => {
                    if p >= 1 && buf[p - 1] == b'<' {
                        br = 0;
                        state = 2;
                    } else if has_allow {
                        tbuf.push(c);
                    }
                }
                _ => {
                    if has_allow {
                        tbuf.push(c);
                    }
                }
            },
            2 => match c {
                b'(' => {
                    if lc != b'"' && lc != b'\'' {
                        lc = b'(';
                        br += 1;
                    }
                }
                b')' => {
                    if lc != b'"' && lc != b'\'' {
                        lc = b')';
                        br -= 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else if br == 0 && p >= 1 && lc != b'"' && buf[p - 1] == b'?' {
                        in_q = 0;
                        state = 0;
                        tbuf.clear();
                    }
                }
                b'"' | b'\'' => {
                    if p >= 1 && buf[p - 1] != b'\\' {
                        if lc == c {
                            lc = 0;
                        } else if lc != b'\\' {
                            lc = c;
                        }
                    }
                    if p != 0 && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'l' | b'L'
                    if p > 4
                        && (buf[p - 1] == b'm' || buf[p - 1] == b'M')
                        && (buf[p - 2] == b'x' || buf[p - 2] == b'X')
                        && buf[p - 3] == b'?'
                        && buf[p - 4] == b'<' =>
                {
                    state = 1;
                    is_xml = true;
                }
                _ => {}
            },
            3 => match c {
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q == 0 {
                        in_q = 0;
                        state = 0;
                        tbuf.clear();
                    }
                }
                b'"' | b'\'' => {
                    if p != 0 && buf[p - 1] != b'\\' && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'-' => {
                    if p >= 2 && buf[p - 1] == b'-' && buf[p - 2] == b'!' {
                        state = 4;
                    }
                }
                b'E' | b'e'
                    if p > 6
                        && buf[p - 1].eq_ignore_ascii_case(&b'p')
                        && buf[p - 2].eq_ignore_ascii_case(&b'y')
                        && buf[p - 3].eq_ignore_ascii_case(&b't')
                        && buf[p - 4].eq_ignore_ascii_case(&b'c')
                        && buf[p - 5].eq_ignore_ascii_case(&b'o')
                        && buf[p - 6].eq_ignore_ascii_case(&b'd') =>
                {
                    state = 1;
                }
                _ => {}
            },
            _ => {
                if c == b'>' && in_q == 0 && p >= 2 && buf[p - 1] == b'-' && buf[p - 2] == b'-' {
                    in_q = 0;
                    state = 0;
                    tbuf.clear();
                }
            }
        }
        p += 1;
    }
    let _ = (lc, br);
    String::from_utf8_lossy(&out).into_owned()
}

/// `php_tag_find()`: normalize `<a href=…>` / `</a>` to `<a>` and look it up in `set`.
fn php_tag_find(tag: &[u8], set: &[u8]) -> bool {
    if tag.is_empty() {
        return false;
    }
    let mut norm: Vec<u8> = Vec::new();
    let mut state = 0;
    let mut t = 0usize;
    let at = |i: usize| -> u8 {
        if i < tag.len() {
            tag[i].to_ascii_lowercase()
        } else {
            0
        }
    };
    let mut c = at(0);
    loop {
        match c {
            b'<' => norm.push(c),
            b'>' | 0 => break,
            _ => {
                if !matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c') {
                    if state == 0 {
                        state = 1;
                    }
                    let prev = if t > 0 { at(t - 1) } else { 0 };
                    if c != b'/' || (prev != b'<' && at(t + 1) != b'>') {
                        norm.push(c);
                    }
                } else if state == 1 {
                    break;
                }
            }
        }
        t += 1;
        c = at(t);
    }
    norm.push(b'>');
    set.windows(norm.len()).any(|w| w == norm.as_slice())
}

/// `is_local_attachment( $url )`.
pub fn is_local_attachment(ctx: &Ctx, url: &str) -> bool {
    let home = rf_core::links::home_url(ctx, "");
    if !url.contains(&home) {
        return false;
    }
    if url.contains(&rf_core::links::home_url(ctx, "/?attachment_id=")) {
        return true;
    }
    let id = crate::bridges::url_to_postid(ctx, url);
    if id != 0
        && let Some(p) = rf_models::posts::get_post(ctx, id).ok().flatten()
        && p.post_type == "attachment"
    {
        return true;
    }
    false
}

/// The result of `wp_upload_bits()`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UploadResult {
    pub file: String,
    pub url: String,
    pub r#type: String,
    /// `false` in PHP when `None`.
    pub error: Option<String>,
}

/// A simplified `wp_unique_filename()` (rf-media owns the full port).
fn unique_filename(ctx: &Ctx, dir: &str, name: &str) -> String {
    let name = rf_formatting::sanitize::sanitize_file_name(ctx, name);
    let (stem, ext) = match name.rfind('.') {
        Some(i) => (name[..i].to_string(), name[i..].to_string()),
        None => (name.clone(), String::new()),
    };
    let mut candidate = name.clone();
    let mut n = 1;
    while std::path::Path::new(&format!("{dir}/{candidate}")).exists() {
        candidate = format!("{stem}-{n}{ext}");
        n += 1;
    }
    candidate
}

/// `wp_upload_bits( $name, null, $bits )` fallback (see [`crate::bridges`]).
pub fn wp_upload_bits_fallback(ctx: &Ctx, name: &str, bits: &[u8]) -> UploadResult {
    let err = |e: String| UploadResult {
        error: Some(e),
        ..Default::default()
    };
    if name.is_empty() {
        return err(t(ctx, "Empty filename"));
    }
    let (ext, mime) = rf_models::posts::counts::wp_check_filetype(ctx, name, None);
    if ext.is_none() && !rf_models::capabilities::current_user_can(ctx, "unfiltered_upload", &[]) {
        return err(t(
            ctx,
            "Sorry, you are not allowed to upload this file type.",
        ));
    }
    let upload = rf_models::attachments::wp_upload_dir(ctx, None, true);
    if let Some(e) = upload.error {
        return UploadResult {
            file: String::new(),
            url: upload.url,
            r#type: String::new(),
            error: Some(e),
        };
    }
    let check = apply_filters(
        ctx,
        "wp_upload_bits",
        json!({"name": name, "bits": php::bytes_value(bits.to_vec()), "time": null}),
        &[],
    );
    if !php::is_array(&check) {
        return err(php::to_str(&check));
    }
    let filename = unique_filename(ctx, &upload.path, name);
    let new_file = format!("{}/{}", upload.path, filename);
    if let Some(parent) = std::path::Path::new(&new_file).parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        let dir = parent.to_string_lossy().into_owned();
        return err(sprintf(
            &t(
                ctx,
                "Unable to create directory %s. Is its parent directory writable by the server?",
            ),
            &[&dir],
        ));
    }
    if std::fs::write(&new_file, bits).is_err() {
        return err(sprintf(&t(ctx, "Could not write file %s"), &[&new_file]));
    }
    UploadResult {
        file: new_file,
        url: format!("{}/{}", upload.url, filename),
        r#type: mime.unwrap_or_default(),
        error: None,
    }
}

/// A user meta value as a string (`$user->first_name` etc.).
pub fn user_meta(ctx: &Ctx, user_id: u64, key: &str) -> String {
    php::to_str(&rf_models::users::get_user_meta(ctx, user_id, key, true))
}

/// `get_post( $id, ARRAY_A )` as the PHP array (`WP_Post::to_array()`): `ID`, `post_parent`,
/// `menu_order` are ints, the rest strings, plus `ancestors`, `page_template`,
/// `post_category`, `tags_input`.
pub fn post_array(ctx: &Ctx, post: &Post) -> Value {
    let mut v = post.to_value();
    if let Some(m) = v.as_object_mut() {
        let anc = rf_models::posts::query::get_post_ancestors(ctx, post.id).unwrap_or_default();
        m.insert("ancestors".into(), json!(anc));
        let tpl = rf_models::meta::get_post_meta(ctx, post.id, "_wp_page_template", true)
            .unwrap_or(Value::from(""));
        m.insert("page_template".into(), json!(php::to_str(&tpl)));
        let cats: Vec<u64> =
            if rf_models::taxonomies::is_object_in_taxonomy(ctx, &post.post_type, "category") {
                match rf_models::terms::wp_get_post_categories(
                    ctx,
                    post.id,
                    &json!({"fields": "ids"}),
                ) {
                    Ok(Ok(rf_models::terms::query::TermsResult::Ids(ids))) => ids,
                    _ => Vec::new(),
                }
            } else {
                Vec::new()
            };
        m.insert("post_category".into(), json!(cats));
        let tags: Vec<String> =
            if rf_models::taxonomies::is_object_in_taxonomy(ctx, &post.post_type, "post_tag") {
                match rf_models::terms::wp_get_post_tags(ctx, post.id, &json!({"fields": "names"}))
                {
                    Ok(Ok(rf_models::terms::query::TermsResult::Strings(s))) => s,
                    _ => Vec::new(),
                }
            } else {
                Vec::new()
            };
        m.insert("tags_input".into(), json!(tags));
    }
    v
}

/// `get_extended( $post )` → (main, extended, more_text), with PHP's exact
/// `preg_replace( '/^[\s]*(.*)[\s]*$/', '\\1', … )` trimming (which only applies when the
/// text is a single line surrounded by whitespace; rf-models' version always strips the
/// leading whitespace).
pub fn get_extended(post: &str) -> (String, String, String) {
    static MORE: Lazy<Regex> = Lazy::new(|| Regex::new(r"<!--more(.*?)?-->").unwrap());
    let (main, extended, more) = match MORE.captures(post) {
        Some(c) => {
            let whole = c.get(0).map(|m| m.range()).unwrap_or(0..0);
            let more = c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default();
            (
                post[..whole.start].to_string(),
                post[whole.end..].to_string(),
                more,
            )
        }
        None => (post.to_string(), String::new(), String::new()),
    };
    (
        trim_single_line(&main),
        trim_single_line(&extended),
        trim_single_line(&more),
    )
}

/// `preg_replace( '/^[\s]*(.*)[\s]*$/', '\\1', $s )` (PCRE `\s` = space, `\t`, `\n`, `\v`,
/// `\f`, `\r`; `.` matches anything but `\n`).
fn trim_single_line(s: &str) -> String {
    let ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r');
    let rest = s.trim_start_matches(ws);
    match rest.find('\n') {
        None => rest.to_string(),
        Some(i) if rest[i..].chars().all(ws) => rest[..i].to_string(),
        Some(_) => s.to_string(),
    }
}

/// `WP_Query::parse_search_terms()` + `get_search_stopwords()` and the term splitting of
/// `WP_Query::parse_search()`: the search terms of `$s` (already unslashed).
pub fn wp_query_search_terms(ctx: &Ctx, s: &str) -> Vec<String> {
    static TERMS: Lazy<fancy_regex::Regex> = Lazy::new(|| {
        fancy_regex::Regex::new(r#"".*?("|$)|((?<=[\t ",+])|^)[^\t ",+]+"#).unwrap()
    });
    static QUOTED: Lazy<Regex> = Lazy::new(|| Regex::new(r#"(?s)^".+"$"#).unwrap());
    let s = s.replace(['\r', '\n'], "");
    let matches: Vec<String> = TERMS
        .find_iter(&s)
        .filter_map(|m| m.ok().map(|m| m.as_str().to_string()))
        .collect();
    if matches.is_empty() {
        return vec![s];
    }
    let words = rf_l10n::_x(
        ctx,
        "about,an,are,as,at,be,by,com,for,from,how,in,is,it,of,on,or,that,the,this,to,was,what,when,where,who,will,with,www",
        "Comma-separated list of search stopwords in your language",
        "default",
    );
    let stopwords: Vec<String> = words
        .split(',')
        .map(|w| w.trim_matches(['\r', '\n', '\t', ' ']).to_string())
        .filter(|w| !w.is_empty())
        .collect();
    let stopwords = apply_filters(ctx, "wp_search_stopwords", json!(stopwords), &[]);
    let stopwords: Vec<String> = php::to_array(&stopwords)
        .into_iter()
        .map(|(_, v)| php::to_str(&v))
        .collect();
    let mut checked = Vec::new();
    for term in matches {
        let term = if QUOTED.is_match(&term) {
            term.trim_matches(['"', '\'']).to_string()
        } else {
            term.trim_matches(['"', '\'', ' ']).to_string()
        };
        if term.is_empty()
            || term == "0"
            || (term.len() == 1 && term.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))
        {
            continue;
        }
        if stopwords.contains(&term.to_lowercase()) {
            continue;
        }
        checked.push(term);
    }
    if checked.is_empty() || checked.len() > 9 {
        return vec![s];
    }
    checked
}

/// The `WHERE` fragment `WP_Query::parse_search()` builds for `$s` (default search
/// columns, `-` exclusion prefix, `post_search_columns` / `wp_query_search_exclusion_prefix`
/// filters), with its `?` parameters. Empty when there is nothing to search.
pub fn wp_query_search_sql(ctx: &Ctx, s: &str, posts_table: &str) -> (String, Vec<String>) {
    let terms = wp_query_search_terms(ctx, s);
    let defaults = ["post_title", "post_excerpt", "post_content"];
    let cols = apply_filters(ctx, "post_search_columns", json!(defaults), &[json!(s)]);
    let mut columns: Vec<&str> = php::to_array(&cols)
        .into_iter()
        .filter_map(|(_, v)| defaults.iter().copied().find(|d| *d == php::to_str(&v)))
        .collect();
    if columns.is_empty() {
        columns = defaults.to_vec();
    }
    let prefix = apply_filters_str(ctx, "wp_query_search_exclusion_prefix", "-", &[]);
    let mut sql = String::new();
    let mut params = Vec::new();
    for term in terms {
        let exclude = !prefix.is_empty() && term.starts_with(&prefix);
        let (like_op, andor, term) = if exclude {
            ("NOT LIKE", "AND", term.get(1..).unwrap_or("").to_string())
        } else {
            ("LIKE", "OR", term)
        };
        let like = format!("%{}%", rf_core::db::esc_like(&term));
        let parts: Vec<String> = columns
            .iter()
            .map(|c| {
                params.push(like.clone());
                format!("({posts_table}.{c} {like_op} ?)")
            })
            .collect();
        if !sql.is_empty() {
            sql.push_str(" AND ");
        }
        sql.push_str(&format!("({})", parts.join(&format!(" {andor} "))));
    }
    if sql.is_empty() {
        return (sql, params);
    }
    let mut sql = format!(" AND ({sql}) ");
    if !rf_models::users::is_user_logged_in(ctx) {
        sql.push_str(&format!(" AND ({posts_table}.post_password = '') "));
    }
    (sql, params)
}

/// Apply a `WP_Query` search (`'s'`) to the result of a `get_posts()` call made without
/// `numberposts`/`offset` limits (rf-models' `get_posts()` does not support `s`): keep the
/// matching posts in order, then apply `offset` / `numberposts`.
pub fn filter_posts_by_search(
    ctx: &Ctx,
    posts: Vec<Post>,
    s: &str,
    offset: usize,
    number: i64,
) -> RfResult<Vec<Post>> {
    let table = ctx.db().posts();
    let (where_sql, params) = wp_query_search_sql(ctx, s, &table);
    let mut matching = posts;
    if !where_sql.is_empty() && !matching.is_empty() {
        let ids: Vec<String> = matching.iter().map(|p| p.id.to_string()).collect();
        let sql = format!(
            "SELECT {table}.ID FROM {table} WHERE {table}.ID IN ({}){where_sql}",
            ids.join(",")
        );
        let found: std::collections::HashSet<u64> = ctx
            .db()
            .get_col(&sql, rf_core::db::params(&params))?
            .into_iter()
            .filter_map(|v| v.parse().ok())
            .collect();
        matching.retain(|p| found.contains(&p.id));
    }
    let it = matching.into_iter().skip(offset);
    Ok(if number < 0 {
        it.collect()
    } else {
        it.take(number as usize).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn php_sprintf() {
        assert_eq!(
            sprintf("Could not write file %1$s (%2$s).", &["a", "b"]),
            "Could not write file a (b)."
        );
        assert_eq!(sprintf("Protected: %s", &["T"]), "Protected: T");
        assert_eq!(sprintf("100%% %d", &["7x"]), "100% 7");
    }

    #[test]
    fn strip_tags_with_allowed() {
        assert_eq!(
            strip_tags_allow("<p>Hi <a href=\"x\">link</a> <b>b</b></p>", "<a>"),
            "Hi <a href=\"x\">link</a> b"
        );
        assert_eq!(
            strip_tags_allow("x <wpcontext>y</wpcontext> <i>z</i>", "<wpcontext>"),
            "x <wpcontext>y</wpcontext> z"
        );
        assert_eq!(strip_tags_allow("a < b <!-- c --> d", "<a>"), "a  d");
    }

    #[test]
    fn extract_urls() {
        let c = "See <a href=\"http://example.com/a?b=1&amp;c=2\">x</a> and https://foo.org/bar. Also 'http://q.net/z'";
        assert_eq!(
            wp_extract_urls(c),
            vec![
                "http://example.com/a?b=1&c=2",
                "https://foo.org/bar.",
                "http://q.net/z"
            ]
        );
    }

    #[test]
    fn xmlrpc_content_helpers() {
        let c = "<title>T</title><category>1,2,</category> body ";
        assert_eq!(xmlrpc_getposttitle(c), "T");
        assert_eq!(
            xmlrpc_getpostcategory(c),
            Some(vec!["1".to_string(), "2".to_string()])
        );
        assert_eq!(xmlrpc_removepostdata(c), "body");
    }

    #[test]
    fn get_extended_trimming() {
        // Expected values from PHP's preg_replace( '/^[\s]*(.*)[\s]*$/', '\\1', $s ).
        for (inp, out) in [
            ("pub body\n\n", "pub body"),
            ("\n\n rest & more", "rest & more"),
            ("  a\nb  ", "  a\nb  "),
            ("a  \n\n", "a  "),
            ("\r\n x \r\n", "x \r"),
            ("  \n  ", ""),
            ("x\r\ny", "x\r\ny"),
        ] {
            assert_eq!(trim_single_line(inp), out, "{inp:?}");
        }
        assert_eq!(
            get_extended("a\n<!--more Read on-->\n b"),
            ("a".into(), "b".into(), "Read on".into())
        );
    }

    #[test]
    fn entity_decode() {
        assert_eq!(
            html_entity_decode("a&amp;b&#039;c&apos;&eacute;&#x41;&bogus;"),
            "a&b'c&apos;éA&bogus;"
        );
    }
}
