//! wp-includes/post-template.php.
//!
//! `post: Option<&Post>` arguments mean "the global `$post`" when `None` (PHP's
//! `get_post( null )`). Functions that echo in PHP have an echoing variant writing to
//! `ctx.echo()` and a `get_*` variant returning the string.

use crate::bridge::theme;
use crate::conditionals as c;
use crate::state::{global_post, with_globals};
use crate::util::{arr, empty, empty_key, get, get_s, is_array, sprintf, vs};
use crate::walker::{WalkerPage, WalkerPageDropdown, walk};
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str, did_action};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::{is_numeric, truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url};
use rf_formatting::sanitize::sanitize_html_class;
use rf_l10n::__;
use rf_models::Post;

/// `get_post( $post )`: `None` = global `$post`.
pub fn resolve_post(ctx: &Ctx, post: Option<&Post>) -> Option<Post> {
    match post {
        Some(p) => Some(p.clone()),
        None => global_post(ctx),
    }
}

/// `get_post( $id )` (`0` = global post).
pub fn post_by_id(ctx: &Ctx, id: u64) -> Option<Post> {
    if id == 0 {
        global_post(ctx)
    } else {
        rf_models::posts::get_post(ctx, id).ok().flatten()
    }
}

/// `get_the_ID()` (`None` = false).
pub fn get_the_id(ctx: &Ctx) -> Option<u64> {
    global_post(ctx).map(|p| p.id)
}

/// `the_ID()`.
pub fn the_id(ctx: &Ctx) {
    ctx.echo(&get_the_id(ctx).map(|i| i.to_string()).unwrap_or_default());
}

/// `get_the_title( $post )`.
pub fn get_the_title(ctx: &Ctx, post: Option<&Post>) -> String {
    let post = resolve_post(ctx, post);
    let mut title = post
        .as_ref()
        .map(|p| p.post_title.clone())
        .unwrap_or_default();
    let id = post.as_ref().map(|p| p.id).unwrap_or(0);
    if !ctx.is_admin()
        && let Some(p) = &post
    {
        if !p.post_password.is_empty() && p.post_password != "0" {
            let fmt = apply_filters_str(
                ctx,
                "protected_title_format",
                __(ctx, "Protected: %s", "default"),
                &[p.to_value()],
            );
            title = sprintf(&fmt, &[&title]);
        } else if p.post_status == "private" {
            let fmt = apply_filters_str(
                ctx,
                "private_title_format",
                __(ctx, "Private: %s", "default"),
                &[p.to_value()],
            );
            title = sprintf(&fmt, &[&title]);
        }
    }
    apply_filters_str(ctx, "the_title", title, &[json!(id)])
}

/// `the_title( $before, $after, $display )` — returns the title when `display` is false.
pub fn the_title(ctx: &Ctx, before: &str, after: &str, display: bool) -> Option<String> {
    let title = get_the_title(ctx, None);
    if title.is_empty() {
        return None;
    }
    let t = format!("{before}{title}{after}");
    if display {
        ctx.echo(&t);
        None
    } else {
        Some(t)
    }
}

/// `the_title_attribute( array( 'before', 'after', 'echo' => false, 'post' ) )`.
pub fn get_the_title_attribute(
    ctx: &Ctx,
    before: &str,
    after: &str,
    post: Option<&Post>,
) -> String {
    let title = get_the_title(ctx, post);
    if title.is_empty() {
        return String::new();
    }
    esc_attr(
        ctx,
        &rf_formatting::phpfn::strip_tags(&format!("{before}{title}{after}")),
    )
}

/// `the_title_attribute()` (echoing).
pub fn the_title_attribute(ctx: &Ctx, before: &str, after: &str, post: Option<&Post>) {
    ctx.echo(&get_the_title_attribute(ctx, before, after, post));
}

/// `get_the_guid( $post )`.
pub fn get_the_guid(ctx: &Ctx, post: Option<&Post>) -> String {
    let p = resolve_post(ctx, post);
    let (g, id) = p.map(|p| (p.guid, p.id)).unwrap_or_default();
    apply_filters_str(ctx, "get_the_guid", g, &[json!(id)])
}

/// `the_guid( $post )`.
pub fn the_guid(ctx: &Ctx, post: Option<&Post>) {
    let p = resolve_post(ctx, post);
    let id = p.as_ref().map(|p| p.id).unwrap_or(0);
    let g = if p.is_some() {
        get_the_guid(ctx, p.as_ref())
    } else {
        String::new()
    };
    ctx.echo(&apply_filters_str(ctx, "the_guid", g, &[json!(id)]));
}

/// `post_password_required( $post )`.
pub fn post_password_required(ctx: &Ctx, post: Option<&Post>) -> bool {
    let p = resolve_post(ctx, post);
    let pv = p.as_ref().map(Post::to_value).unwrap_or(Value::Null);
    let pw = p
        .as_ref()
        .map(|p| p.post_password.clone())
        .unwrap_or_default();
    if pw.is_empty() || pw == "0" {
        return apply_filters_bool(ctx, "post_password_required", false, &[pv]);
    }
    let cookie = format!(
        "wp-postpass_{}",
        rf_auth::constants::cookie_constants(ctx).cookiehash
    );
    let Some(hash) = ctx.req.cookies.get(&cookie).cloned() else {
        return apply_filters_bool(ctx, "post_password_required", true, &[pv]);
    };
    let hash = rf_formatting::phpfn::stripslashes(&hash);
    let required = if !hash.starts_with("$P$B") {
        true
    } else {
        !rf_auth::phpass::PasswordHash::new(8, true).check_password(&pw, &hash)
    };
    apply_filters_bool(ctx, "post_password_required", required, &[pv])
}

/// `get_the_content( $more_link_text, $strip_teaser, $post )`. `more_link_text`: `None`
/// = PHP `null` (the default "Continue reading" link).
pub fn get_the_content(
    ctx: &Ctx,
    more_link_text: Option<&str>,
    strip_teaser: bool,
    post: Option<&Post>,
) -> String {
    let Some(p) = resolve_post(ctx, post) else {
        return String::new();
    };
    let (page, more, pages, multipage) = if post.is_none() && did_action(ctx, "the_post") > 0 {
        with_globals(ctx, |g| {
            (g.page.unwrap_or(0), g.more, g.pages.clone(), g.multipage)
        })
    } else {
        let e = crate::conditionals::generate_postdata(ctx, &p);
        (e.page, e.more, e.pages, e.multipage)
    };
    let mut more_link_text: String = match more_link_text {
        Some(t) => t.to_string(),
        None => format!(
            "<span aria-label=\"{}\">{}</span>",
            sprintf(
                &__(ctx, "Continue reading %s", "default"),
                &[&get_the_title_attribute(ctx, "", "", Some(&p))]
            ),
            __(ctx, "(more&hellip;)", "default")
        ),
    };
    let mut strip_teaser = strip_teaser;
    if post_password_required(ctx, Some(&p)) {
        return get_the_password_form(ctx, Some(&p));
    }
    let mut page = page;
    if page > pages.len() as i64 {
        page = pages.len() as i64;
    }
    let mut content = pages
        .get((page - 1).max(0) as usize)
        .cloned()
        .unwrap_or_default();
    static MORE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"<!--more(.*?)?-->").expect("valid regex"));
    static MORE_BLOCK: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"<!-- /?wp:more(.*?) -->").expect("valid regex"));
    let re = &*MORE;
    let mut has_teaser = false;
    let parts: Vec<String> = if let Some(m) = re.captures(&content) {
        let whole = m[0].to_string();
        let inner = m.get(1).map(|x| x.as_str().to_string()).unwrap_or_default();
        if content.contains("<!-- wp:more ") || content.contains("<!-- wp:more -->") {
            content = MORE_BLOCK
                .replace_all(&content, "")
                .into_owned();
        }
        if !inner.is_empty() && inner != "0" && !more_link_text.is_empty() && more_link_text != "0"
        {
            more_link_text = rf_formatting::phpfn::strip_tags(
                &rf_formatting::kses::wp_kses_no_null(inner.trim(), true),
            );
        }
        has_teaser = true;
        content
            .splitn(2, whole.as_str())
            .map(str::to_string)
            .collect()
    } else {
        vec![content.clone()]
    };
    if p.post_content.contains("<!--noteaser-->") && (!multipage || page == 1) {
        strip_teaser = true;
    }
    let mut teaser = parts[0].clone();
    if more && strip_teaser && has_teaser {
        teaser = String::new();
    }
    let mut output = teaser;
    if parts.len() > 1 {
        if more {
            output.push_str(&format!("<span id=\"more-{}\"></span>{}", p.id, parts[1]));
        } else {
            if !more_link_text.is_empty() && more_link_text != "0" {
                let link = format!(
                    " <a href=\"{}#more-{}\" class=\"more-link\">{more_link_text}</a>",
                    crate::links::get_permalink(ctx, &p),
                    p.id
                );
                output.push_str(&apply_filters_str(
                    ctx,
                    "the_content_more_link",
                    link,
                    &[json!(more_link_text)],
                ));
            }
            output = rf_formatting::text::force_balance_tags(&output);
        }
    }
    output
}

/// `the_content( $more_link_text, $strip_teaser )` as a string (what PHP echoes).
pub fn get_the_content_filtered(
    ctx: &Ctx,
    more_link_text: Option<&str>,
    strip_teaser: bool,
) -> String {
    let content = get_the_content(ctx, more_link_text, strip_teaser, None);
    apply_filters_str(ctx, "the_content", content, &[]).replace("]]>", "]]&gt;")
}

/// `the_content()`.
pub fn the_content(ctx: &Ctx, more_link_text: Option<&str>, strip_teaser: bool) {
    let s = get_the_content_filtered(ctx, more_link_text, strip_teaser);
    ctx.echo(&s);
}

/// `get_the_excerpt( $post )`.
pub fn get_the_excerpt(ctx: &Ctx, post: Option<&Post>) -> String {
    let Some(p) = resolve_post(ctx, post) else {
        return String::new();
    };
    if post_password_required(ctx, Some(&p)) {
        return __(
            ctx,
            "There is no excerpt because this is a protected post.",
            "default",
        );
    }
    apply_filters_str(
        ctx,
        "get_the_excerpt",
        p.post_excerpt.clone(),
        &[p.to_value()],
    )
}

/// `the_excerpt()`.
pub fn the_excerpt(ctx: &Ctx) {
    let e = get_the_excerpt(ctx, None);
    ctx.echo(&apply_filters_str(ctx, "the_excerpt", e, &[]));
}

/// `has_excerpt( $post )`.
pub fn has_excerpt(ctx: &Ctx, post: Option<&Post>) -> bool {
    resolve_post(ctx, post).is_some_and(|p| !p.post_excerpt.is_empty() && p.post_excerpt != "0")
}

/// `wp_trim_excerpt( $text, $post )` (the default `get_the_excerpt` filter).
pub fn wp_trim_excerpt(ctx: &Ctx, text: &str, post: Option<&Post>) -> String {
    let p = resolve_post(ctx, post);
    rf_formatting::text::wp_trim_excerpt(ctx, text, |ctx| {
        let Some(p) = p else { return String::new() };
        let text = get_the_content(ctx, Some(""), false, Some(&p));
        let text = rf_formatting::shortcodes::strip_shortcodes(ctx, &text);
        let text = rf_blocks::render::excerpt_remove_blocks(ctx, &text);
        let text = rf_blocks::render::excerpt_remove_footnotes(&text);
        let image = rf_core::hooks::get_callback(ctx, "the_content", "wp_filter_content_tags");
        let blocks = rf_core::hooks::get_callback(ctx, "the_content", "do_blocks");
        if let Some((pr, _)) = &image {
            rf_core::hooks::remove_filter(ctx, "the_content", "wp_filter_content_tags", Some(*pr));
        }
        if let Some((pr, _)) = &blocks {
            rf_core::hooks::remove_filter(ctx, "the_content", "do_blocks", Some(*pr));
        }
        let out = apply_filters_str(ctx, "the_content", text, &[]);
        if let Some((pr, cb)) = blocks {
            rf_core::hooks::add_filter_arc(ctx, "the_content", "do_blocks", pr, cb);
        }
        if let Some((pr, cb)) = image {
            rf_core::hooks::add_filter_arc(ctx, "the_content", "wp_filter_content_tags", pr, cb);
        }
        out
    })
}

fn split_classes(v: &Value) -> Vec<Value> {
    if is_array(v) {
        arr(v)
    } else {
        static WS: once_cell::sync::Lazy<regex::Regex> =
            once_cell::sync::Lazy::new(|| regex::Regex::new(r"\s+").expect("valid regex"));
        WS.split(&vs(v))
            .map(|s| json!(s))
            .collect()
    }
}

fn term_class(ctx: &Ctx, slug: &str, term_id: u64) -> String {
    let c = sanitize_html_class(ctx, slug, &term_id.to_string());
    if is_numeric(&c) || c.trim_matches('-').is_empty() {
        term_id.to_string()
    } else {
        c
    }
}

/// `get_post_class( $css_class, $post )`.
pub fn get_post_class(ctx: &Ctx, css_class: &Value, post: Option<&Post>) -> Vec<String> {
    let p = resolve_post(ctx, post);
    let (mut classes, css_class): (Vec<String>, Value) = if truthy(css_class) {
        let l = split_classes(css_class);
        (
            l.iter().map(|c| esc_attr(ctx, &vs(c))).collect(),
            Value::Array(l),
        )
    } else {
        (Vec::new(), json!([]))
    };
    let Some(p) = p else { return classes };
    classes.push(format!("post-{}", p.id));
    if !ctx.is_admin() {
        classes.push(p.post_type.clone());
    }
    classes.push(format!("type-{}", p.post_type));
    classes.push(format!("status-{}", p.post_status));
    if rf_models::post_types::post_type_supports(ctx, &p.post_type, "post-formats") {
        match rf_models::posts::formats::get_post_format(ctx, p.id)
            .ok()
            .flatten()
        {
            Some(f) if !f.is_empty() => {
                classes.push(format!("format-{}", sanitize_html_class(ctx, &f, "")))
            }
            _ => classes.push("format-standard".into()),
        }
    }
    let ppr = post_password_required(ctx, Some(&p));
    if ppr {
        classes.push("post-password-required".into());
    } else if !p.post_password.is_empty() && p.post_password != "0" {
        classes.push("post-password-protected".into());
    }
    if theme(ctx).current_theme_supports(ctx, "post-thumbnails")
        && rf_models::attachments::has_post_thumbnail(ctx, p.id).unwrap_or(false)
        && !c::is_attachment(ctx, &json!(p.id))
        && !ppr
    {
        classes.push("has-post-thumbnail".into());
    }
    if rf_models::posts::is_sticky(ctx, p.id) {
        if c::is_home(ctx) && !c::is_paged(ctx) {
            classes.push("sticky".into());
        } else if ctx.is_admin() {
            classes.push("status-sticky".into());
        }
    }
    classes.push("hentry".into());
    let taxes: Vec<Value> =
        rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({"public": true}), "and")
            .iter()
            .map(|t| json!(t.name))
            .collect();
    let taxes = apply_filters(
        ctx,
        "post_class_taxonomies",
        Value::Array(taxes),
        &[json!(p.id), json!(classes), css_class.clone()],
    );
    for tax in arr(&taxes).iter().map(vs) {
        if !rf_models::posts::is_object_in_taxonomy(ctx, &p.post_type, &tax) {
            continue;
        }
        let terms = match rf_models::terms::get_the_terms(ctx, p.id, &tax) {
            Ok(Ok(Some(t))) => t,
            _ => Vec::new(),
        };
        for term in terms {
            if term.slug.is_empty() || term.slug == "0" {
                continue;
            }
            let tc = term_class(ctx, &term.slug, term.term_id);
            if tax == "post_tag" {
                classes.push(format!("tag-{tc}"));
            } else {
                classes.push(sanitize_html_class(
                    ctx,
                    &format!("{tax}-{tc}"),
                    &format!("{tax}-{}", term.term_id),
                ));
            }
        }
    }
    let classes: Vec<String> = classes.iter().map(|c| esc_attr(ctx, c)).collect();
    let classes = apply_filters(ctx, "post_class", json!(classes), &[css_class, json!(p.id)]);
    let mut out: Vec<String> = Vec::new();
    for c in arr(&classes).iter().map(vs) {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// `post_class( $css_class, $post )`.
pub fn post_class(ctx: &Ctx, css_class: &Value, post: Option<&Post>) {
    let c = get_post_class(ctx, css_class, post).join(" ");
    ctx.echo(&format!("class=\"{}\"", esc_attr(ctx, &c)));
}

/// `get_body_class( $css_class )`.
pub fn get_body_class(ctx: &Ctx, css_class: &Value) -> Vec<String> {
    let q = crate::state::main_query(ctx);
    let mut classes: Vec<String> = Vec::new();
    let na = c::NO_ARG;
    if rf_l10n::is_rtl(ctx) {
        classes.push("rtl".into());
    }
    if c::is_front_page(ctx) {
        classes.push("home".into());
    }
    if c::is_home(ctx) {
        classes.push("blog".into());
    }
    if c::is_privacy_policy(ctx) {
        classes.push("privacy-policy".into());
    }
    if c::is_archive(ctx) {
        classes.push("archive".into());
    }
    if c::is_date(ctx) {
        classes.push("date".into());
    }
    if c::is_search(ctx) {
        classes.push("search".into());
        classes.push(
            if q.data().posts.is_empty() {
                "search-no-results"
            } else {
                "search-results"
            }
            .into(),
        );
    }
    if c::is_paged(ctx) {
        classes.push("paged".into());
    }
    if c::is_attachment(ctx, na) {
        classes.push("attachment".into());
    }
    if c::is_404(ctx) {
        classes.push("error404".into());
    }
    let t = theme(ctx);
    if c::is_singular(ctx, na) {
        let qp = q.get_queried_object(ctx).and_then(|o| o.as_post().cloned());
        let (post_id, post_type) = qp
            .as_ref()
            .map(|p| (p.id, p.post_type.clone()))
            .unwrap_or_default();
        classes.push("wp-singular".into());
        if is_page_template(ctx, na) {
            classes.push(format!("{post_type}-template"));
            let slug = qp
                .as_ref()
                .map(|p| crate::template::get_page_template_slug(ctx, p))
                .unwrap_or_default();
            for part in slug.split('/') {
                let base = rf_formatting::phpfn::basename(part, ".php");
                classes.push(format!(
                    "{post_type}-template-{}",
                    sanitize_html_class(ctx, &base.replace(['.', '/'], "-"), "")
                ));
            }
            classes.push(format!(
                "{post_type}-template-{}",
                sanitize_html_class(ctx, &slug.replace('.', "-"), "")
            ));
        } else {
            classes.push(format!("{post_type}-template-default"));
        }
        if c::is_single(ctx, na) {
            classes.push("single".into());
        }
        if c::is_single(ctx, na)
            && let Some(p) = &qp
        {
            classes.push(format!(
                "single-{}",
                sanitize_html_class(ctx, &p.post_type, &post_id.to_string())
            ));
            classes.push(format!("postid-{post_id}"));
            if rf_models::post_types::post_type_supports(ctx, &p.post_type, "post-formats") {
                match rf_models::posts::formats::get_post_format(ctx, p.id)
                    .ok()
                    .flatten()
                {
                    Some(f) if !f.is_empty() => classes.push(format!(
                        "single-format-{}",
                        sanitize_html_class(ctx, &f, "")
                    )),
                    _ => classes.push("single-format-standard".into()),
                }
            }
        }
        if c::is_attachment(ctx, na) {
            let mime = rf_models::posts::get_post_mime_type(ctx, post_id)
                .ok()
                .flatten()
                .unwrap_or_default();
            let mut m = mime.clone();
            for pre in [
                "application/",
                "image/",
                "text/",
                "audio/",
                "video/",
                "music/",
            ] {
                m = m.replace(pre, "");
            }
            classes.push(format!("attachmentid-{post_id}"));
            classes.push(format!("attachment-{m}"));
        } else if c::is_page(ctx, na) {
            classes.push("page".into());
            classes.push(format!("page-id-{post_id}"));
            if rf_models::posts::query::get_pages(ctx, &json!({"parent": post_id, "number": 1}))
                .ok()
                .flatten()
                .is_some_and(|v| !v.is_empty())
            {
                classes.push("page-parent".into());
            }
            if let Some(p) = &qp
                && p.post_parent != 0
            {
                classes.push("page-child".into());
                classes.push(format!("parent-pageid-{}", p.post_parent));
            }
        }
    } else if c::is_archive(ctx) {
        if c::is_post_type_archive(ctx, na) {
            classes.push("post-type-archive".into());
            let pt = c::get_query_var(ctx, "post_type", json!(""));
            let pt = if is_array(&pt) {
                arr(&pt).into_iter().next().unwrap_or(Value::Null)
            } else {
                pt
            };
            classes.push(format!(
                "post-type-archive-{}",
                sanitize_html_class(ctx, &vs(&pt), "")
            ));
        } else if c::is_author(ctx, na) {
            classes.push("author".into());
            if let Some(u) = q.get_queried_object(ctx).and_then(|o| o.as_user().cloned()) {
                classes.push(format!(
                    "author-{}",
                    sanitize_html_class(ctx, &u.user_nicename, &u.id.to_string())
                ));
                classes.push(format!("author-{}", u.id));
            }
        } else if c::is_category(ctx, na) || c::is_tag(ctx, na) {
            let prefix = if c::is_category(ctx, na) {
                "category"
            } else {
                "tag"
            };
            classes.push(prefix.into());
            if let Some(t) = q.get_queried_object(ctx).and_then(|o| o.as_term().cloned()) {
                classes.push(format!("{prefix}-{}", term_class(ctx, &t.slug, t.term_id)));
                classes.push(format!("{prefix}-{}", t.term_id));
            }
        } else if c::is_tax(ctx, na, na)
            && let Some(t) = q.get_queried_object(ctx).and_then(|o| o.as_term().cloned())
        {
            classes.push(format!("tax-{}", sanitize_html_class(ctx, &t.taxonomy, "")));
            classes.push(format!("term-{}", term_class(ctx, &t.slug, t.term_id)));
            classes.push(format!("term-{}", t.term_id));
        }
    }
    if rf_models::users::is_user_logged_in(ctx) {
        classes.push("logged-in".into());
    }
    if t.is_admin_bar_showing(ctx) {
        classes.push("admin-bar".into());
        classes.push("no-customize-support".into());
    }
    if t.current_theme_supports(ctx, "custom-background")
        && (json!(t.get_background_color(ctx))
            != crate::bridge::theme_support_arg(ctx, "custom-background", "default-color")
            || !t.get_background_image(ctx).is_empty())
    {
        classes.push("custom-background".into());
    }
    if t.has_custom_logo(ctx) {
        classes.push("wp-custom-logo".into());
    }
    if t.current_theme_supports(ctx, "responsive-embeds") {
        classes.push("wp-embed-responsive".into());
    }
    let mut page = q.get("page", json!(""));
    if !truthy(&page) || value_intval(&page) < 2 {
        page = q.get("paged", json!(""));
    }
    let pn = value_intval(&page);
    if truthy(&page) && pn > 1 && !c::is_404(ctx) {
        let ps = vs(&page);
        classes.push(format!("paged-{ps}"));
        let kind = if c::is_single(ctx, na) {
            Some("single-paged")
        } else if c::is_page(ctx, na) {
            Some("page-paged")
        } else if c::is_category(ctx, na) {
            Some("category-paged")
        } else if c::is_tag(ctx, na) {
            Some("tag-paged")
        } else if c::is_date(ctx) {
            Some("date-paged")
        } else if c::is_author(ctx, na) {
            Some("author-paged")
        } else if c::is_search(ctx) {
            Some("search-paged")
        } else if c::is_post_type_archive(ctx, na) {
            Some("post-type-paged")
        } else {
            None
        };
        if let Some(k) = kind {
            classes.push(format!("{k}-{ps}"));
        }
    }
    classes.push(format!(
        "wp-theme-{}",
        sanitize_html_class(ctx, &t.get_template(ctx), "")
    ));
    if t.is_child_theme(ctx) {
        classes.push(format!(
            "wp-child-theme-{}",
            sanitize_html_class(ctx, &t.get_stylesheet(ctx), "")
        ));
    }
    let css_class = if truthy(css_class) {
        let l = split_classes(css_class);
        classes.extend(l.iter().map(vs));
        Value::Array(l)
    } else {
        json!([])
    };
    let classes: Vec<String> = classes.iter().map(|c| esc_attr(ctx, c)).collect();
    let classes = apply_filters(ctx, "body_class", json!(classes), &[css_class]);
    let mut out: Vec<String> = Vec::new();
    for c in arr(&classes).iter().map(vs) {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// `body_class( $css_class )`.
pub fn body_class(ctx: &Ctx, css_class: &Value) {
    let c = get_body_class(ctx, css_class).join(" ");
    ctx.echo(&format!("class=\"{}\"", esc_attr(ctx, &c)));
}

/// `_wp_link_page( $i )`.
pub fn wp_link_page(ctx: &Ctx, i: i64) -> String {
    let p = global_post(ctx);
    let permalink = p
        .as_ref()
        .map(|p| crate::links::get_permalink(ctx, p))
        .unwrap_or_default();
    let mut url = if i == 1 {
        permalink
    } else {
        let status = p
            .as_ref()
            .map(|p| p.post_status.clone())
            .unwrap_or_default();
        if !crate::links::provider(ctx).using_permalinks(ctx)
            || status == "draft"
            || status == "pending"
        {
            rf_core::util::add_query_arg(&[("page", Some(&i.to_string()))], &permalink)
        } else if get_option_str(ctx, "show_on_front") == "page"
            && p.as_ref()
                .is_some_and(|p| value_intval(&get_option(ctx, "page_on_front")) == p.id as i64)
        {
            format!(
                "{}{}",
                rf_core::util::trailingslashit(&permalink),
                crate::links::user_trailingslashit(ctx, &format!("page/{i}"), "single_paged")
            )
        } else {
            format!(
                "{}{}",
                rf_core::util::trailingslashit(&permalink),
                crate::links::user_trailingslashit(ctx, &i.to_string(), "single_paged")
            )
        }
    };
    if c::is_preview(ctx)
        && let Some(p) = &p
    {
        let mut qa: Vec<(String, String)> = Vec::new();
        if p.post_status != "draft"
            && let (Some(pid), Some(pn)) = (
                ctx.req.get.get("preview_id"),
                ctx.req.get.get("preview_nonce"),
            )
        {
            qa.push((
                "preview_id".into(),
                rf_formatting::phpfn::stripslashes(&vs(pid)),
            ));
            qa.push((
                "preview_nonce".into(),
                rf_formatting::phpfn::stripslashes(&vs(pn)),
            ));
        }
        url = get_preview_post_link(ctx, p, &qa, &url);
    }
    format!(
        "<a href=\"{}\" class=\"post-page-numbers\">",
        esc_url(ctx, &url)
    )
}

/// `get_preview_post_link( $post, $query_args, $preview_link )`.
pub fn get_preview_post_link(
    ctx: &Ctx,
    post: &Post,
    query_args: &[(String, String)],
    preview_link: &str,
) -> String {
    let base = if preview_link.is_empty() {
        crate::links::get_permalink(ctx, post)
    } else {
        preview_link.to_string()
    };
    let mut args: Vec<(&str, Option<&str>)> = query_args
        .iter()
        .map(|(k, v)| (k.as_str(), Some(v.as_str())))
        .collect();
    args.push(("preview", Some("true")));
    let link = rf_core::util::add_query_arg(&args, &base);
    apply_filters_str(ctx, "preview_post_link", link, &[post.to_value()])
}

/// `wp_link_pages( $args )` — returns the HTML; echoes it when `echo` is truthy.
pub fn wp_link_pages(ctx: &Ctx, args: &Value) -> String {
    let defaults = json!({
        "before": format!("<p class=\"post-nav-links\">{}", __(ctx, "Pages:", "default")), "after": "</p>",
        "link_before": "", "link_after": "", "aria_current": "page", "next_or_number": "number", "separator": " ",
        "nextpagelink": __(ctx, "Next page", "default"), "previouspagelink": __(ctx, "Previous page", "default"),
        "pagelink": "%", "echo": 1
    });
    let pa = apply_filters(
        ctx,
        "wp_link_pages_args",
        rf_core::util::wp_parse_args(args, &defaults),
        &[],
    );
    let a = crate::util::to_map(&pa);
    let (page, numpages, multipage, more) = with_globals(ctx, |g| {
        (g.page.unwrap_or(0), g.numpages, g.multipage, g.more)
    });
    let mut output = String::new();
    if multipage {
        if get_s(&a, "next_or_number") == "number" {
            output.push_str(&get_s(&a, "before"));
            for i in 1..=numpages {
                let mut link = format!(
                    "{}{}{}",
                    get_s(&a, "link_before"),
                    get_s(&a, "pagelink").replace('%', &i.to_string()),
                    get_s(&a, "link_after")
                );
                if i != page || (!more && page == 1) {
                    link = format!("{}{link}</a>", wp_link_page(ctx, i));
                } else if i == page {
                    link = format!(
                        "<span class=\"post-page-numbers current\" aria-current=\"{}\">{link}</span>",
                        esc_attr(ctx, &get_s(&a, "aria_current"))
                    );
                }
                let link = apply_filters_str(ctx, "wp_link_pages_link", link, &[json!(i)]);
                output.push_str(if i == 1 { " " } else { "" });
                if i != 1 {
                    output.push_str(&get_s(&a, "separator"));
                }
                output.push_str(&link);
            }
            output.push_str(&get_s(&a, "after"));
        } else if more {
            output.push_str(&get_s(&a, "before"));
            let prev = page - 1;
            if prev > 0 {
                let link = format!(
                    "{}{}{}{}</a>",
                    wp_link_page(ctx, prev),
                    get_s(&a, "link_before"),
                    get_s(&a, "previouspagelink"),
                    get_s(&a, "link_after")
                );
                output.push_str(&apply_filters_str(
                    ctx,
                    "wp_link_pages_link",
                    link,
                    &[json!(prev)],
                ));
            }
            let next = page + 1;
            if next <= numpages {
                if prev != 0 {
                    output.push_str(&get_s(&a, "separator"));
                }
                let link = format!(
                    "{}{}{}{}</a>",
                    wp_link_page(ctx, next),
                    get_s(&a, "link_before"),
                    get_s(&a, "nextpagelink"),
                    get_s(&a, "link_after")
                );
                output.push_str(&apply_filters_str(
                    ctx,
                    "wp_link_pages_link",
                    link,
                    &[json!(next)],
                ));
            }
            output.push_str(&get_s(&a, "after"));
        }
    }
    let html = apply_filters_str(ctx, "wp_link_pages", output, std::slice::from_ref(args));
    if truthy(&get(&a, "echo")) {
        ctx.echo(&html);
    }
    html
}

/// `get_post_custom( $post_id )`.
pub fn get_post_custom(ctx: &Ctx, post_id: u64) -> Map<String, Value> {
    let id = if post_id == 0 {
        get_the_id(ctx).unwrap_or(0)
    } else {
        post_id
    };
    crate::util::to_map(&rf_models::meta::get_post_meta(ctx, id, "", false).unwrap_or(Value::Null))
}

/// `post_custom( $key )` (`Value::Bool(false)` when unset).
pub fn post_custom(ctx: &Ctx, key: &str) -> Value {
    let custom = get_post_custom(ctx, 0);
    match custom.get(key) {
        None => json!(false),
        Some(v) => {
            let a = arr(v);
            if a.len() == 1 {
                a[0].clone()
            } else {
                v.clone()
            }
        }
    }
}

/// `get_post_custom_keys( $post_id )` with `0` = the current post (`None` when empty).
pub fn get_post_custom_keys(ctx: &Ctx, post_id: u64) -> Option<Vec<String>> {
    let c = get_post_custom(ctx, post_id);
    (!c.is_empty()).then(|| c.keys().cloned().collect())
}

/// `get_post_custom_values( $key, $post_id )` with `0` = the current post.
pub fn get_post_custom_values(ctx: &Ctx, key: &str, post_id: u64) -> Option<Vec<String>> {
    if key.is_empty() {
        return None;
    }
    let c = get_post_custom(ctx, post_id);
    c.get(key)
        .map(|v| arr(v).iter().map(rf_core::php::to_php_string).collect())
}

/// `the_meta()` (deprecated in 6.0.2, still shipped): the current post's public custom
/// fields as `<ul class='post-meta'>`. Echoes and returns the markup.
pub fn the_meta(ctx: &Ctx) -> String {
    let mut out = String::new();
    let Some(keys) = get_post_custom_keys(ctx, 0) else {
        return out;
    };
    let mut li_html = String::new();
    for key in &keys {
        let keyt = key.trim_matches(|c: char| " \t\n\r\0\x0B".contains(c));
        if rf_models::meta::is_protected_meta(ctx, keyt, "post") {
            continue;
        }
        let values: Vec<String> = get_post_custom_values(ctx, key, 0)
            .unwrap_or_default()
            .iter()
            .map(|v| {
                v.trim_matches(|c: char| " \t\n\r\0\x0B".contains(c))
                    .to_string()
            })
            .collect();
        let value = values.join(", ");
        let label = sprintf(
            &rf_l10n::_x(ctx, "%s:", "Post custom field name", "default"),
            &[key.as_str()],
        );
        let html = format!(
            "<li><span class='post-meta-key'>{}</span> {}</li>\n",
            esc_html(ctx, &label),
            esc_html(ctx, &value)
        );
        li_html.push_str(&apply_filters_str(
            ctx,
            "the_meta_key",
            html,
            &[json!(key), json!(value)],
        ));
    }
    if !li_html.is_empty() {
        out = format!("<ul class='post-meta'>\n{li_html}</ul>\n");
        ctx.echo(&out);
    }
    out
}

/// `walk_page_tree( $pages, $depth, $current_page, $args )` with the default walker.
pub fn walk_page_tree(
    ctx: &Ctx,
    pages: &[Post],
    depth: i64,
    current_page: i64,
    args: &Map<String, Value>,
) -> String {
    let mut args = args.clone();
    let mut with_children = Map::new();
    for p in pages {
        if p.post_parent != 0 {
            with_children.insert(p.post_parent.to_string(), json!(true));
        }
    }
    if !with_children.is_empty() {
        let mut existing = match args.get("pages_with_children") {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        existing.extend(with_children);
        args.insert("pages_with_children".into(), Value::Object(existing));
    }
    if let Some(mut w) = crate::walker::custom_page_walker(ctx, &args) {
        return walk(
            &mut *w,
            ctx,
            pages,
            depth,
            &mut args,
            &[json!(current_page)],
        );
    }
    walk(
        &mut WalkerPage::default(),
        ctx,
        pages,
        depth,
        &mut args,
        &[json!(current_page)],
    )
}

/// `walk_page_dropdown_tree( $pages, $depth, $args )` with the default walker.
pub fn walk_page_dropdown_tree(
    ctx: &Ctx,
    pages: &[Post],
    depth: i64,
    args: &Map<String, Value>,
) -> String {
    let mut args = args.clone();
    if let Some(mut w) = crate::walker::custom_page_walker(ctx, &args) {
        return walk(&mut *w, ctx, pages, depth, &mut args, &[]);
    }
    walk(
        &mut WalkerPageDropdown::default(),
        ctx,
        pages,
        depth,
        &mut args,
        &[],
    )
}

/// `wp_dropdown_pages( $args )` — returns the HTML; echoes when `echo` is truthy.
pub fn wp_dropdown_pages(ctx: &Ctx, args: &Value) -> String {
    let defaults = json!({"depth": 0, "child_of": 0, "selected": 0, "echo": 1, "name": "page_id", "id": "", "class": "",
        "show_option_none": "", "show_option_no_change": "", "option_none_value": "", "value_field": "ID"});
    let mut a = crate::util::to_map(&rf_core::util::wp_parse_args(args, &defaults));
    let pages = rf_models::posts::query::get_pages(ctx, &Value::Object(a.clone()))
        .ok()
        .flatten()
        .unwrap_or_default();
    let mut output = String::new();
    if empty_key(&a, "id") {
        let n = get(&a, "name");
        a.insert("id".into(), n);
    }
    if !pages.is_empty() {
        let class = if empty_key(&a, "class") {
            String::new()
        } else {
            format!(" class='{}'", esc_attr(ctx, &get_s(&a, "class")))
        };
        output = format!(
            "<select name='{}'{class} id='{}'>\n",
            esc_attr(ctx, &get_s(&a, "name")),
            esc_attr(ctx, &get_s(&a, "id"))
        );
        if truthy(&get(&a, "show_option_no_change")) {
            output.push_str(&format!(
                "\t<option value=\"-1\">{}</option>\n",
                get_s(&a, "show_option_no_change")
            ));
        }
        if truthy(&get(&a, "show_option_none")) {
            output.push_str(&format!(
                "\t<option value=\"{}\">{}</option>\n",
                esc_attr(ctx, &get_s(&a, "option_none_value")),
                get_s(&a, "show_option_none")
            ));
        }
        output.push_str(&walk_page_dropdown_tree(
            ctx,
            &pages,
            value_intval(&get(&a, "depth")),
            &a,
        ));
        output.push_str("</select>\n");
    }
    let pv: Vec<Value> = pages.iter().map(Post::to_value).collect();
    let html = apply_filters_str(
        ctx,
        "wp_dropdown_pages",
        output,
        &[Value::Object(a.clone()), Value::Array(pv)],
    );
    if truthy(&get(&a, "echo")) {
        ctx.echo(&html);
    }
    html
}

/// `wp_list_pages( $args )` — returns the HTML (and echoes it when `echo` is truthy).
pub fn wp_list_pages(ctx: &Ctx, args: &Value) -> String {
    let defaults = json!({"depth": 0, "show_date": "", "date_format": get_option(ctx, "date_format"), "child_of": 0, "exclude": "",
        "title_li": __(ctx, "Pages", "default"), "echo": 1, "authors": "", "sort_column": "menu_order, post_title",
        "link_before": "", "link_after": "", "item_spacing": "preserve", "walker": ""});
    let mut a = crate::util::to_map(&rf_core::util::wp_parse_args(args, &defaults));
    if !matches!(a.get("item_spacing"), Some(Value::String(s)) if s == "preserve" || s == "discard")
    {
        a.insert("item_spacing".into(), json!("preserve"));
    }
    let mut output = String::new();
    let mut current_page: i64 = 0;
    let exclude: String = get_s(&a, "exclude")
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == ',')
        .collect();
    let ex_arr: Vec<Value> = if exclude.is_empty() || exclude == "0" {
        vec![]
    } else {
        exclude.split(',').map(|s| json!(s)).collect()
    };
    let ex = apply_filters(ctx, "wp_list_pages_excludes", Value::Array(ex_arr), &[]);
    a.insert(
        "exclude".into(),
        json!(arr(&ex).iter().map(vs).collect::<Vec<_>>().join(",")),
    );
    a.insert("hierarchical".into(), json!(0));
    let pages = rf_models::posts::query::get_pages(ctx, &Value::Object(a.clone()))
        .ok()
        .flatten()
        .unwrap_or_default();
    if !pages.is_empty() {
        let title_li = get(&a, "title_li");
        if truthy(&title_li) {
            output.push_str(&format!("<li class=\"pagenav\">{}<ul>", vs(&title_li)));
        }
        let q = crate::state::main_query(ctx);
        if c::is_page(ctx, c::NO_ARG) || c::is_attachment(ctx, c::NO_ARG) || q.is_posts_page() {
            current_page = c::get_queried_object_id(ctx);
        } else if c::is_singular(ctx, c::NO_ARG)
            && let Some(p) = c::get_queried_object(ctx).and_then(|o| o.as_post().cloned())
            && rf_models::post_types::is_post_type_hierarchical(ctx, &p.post_type)
        {
            current_page = p.id as i64;
        }
        output.push_str(&walk_page_tree(
            ctx,
            &pages,
            value_intval(&get(&a, "depth")),
            current_page,
            &a,
        ));
        if truthy(&title_li) {
            output.push_str("</ul></li>");
        }
    }
    let pv: Vec<Value> = pages.iter().map(Post::to_value).collect();
    let html = apply_filters_str(
        ctx,
        "wp_list_pages",
        output,
        &[Value::Object(a.clone()), Value::Array(pv)],
    );
    if truthy(&get(&a, "echo")) {
        ctx.echo(&html);
    }
    html
}

/// `wp_page_menu( $args )` — returns the HTML (and echoes it when `echo` is truthy).
pub fn wp_page_menu(ctx: &Ctx, args: &Value) -> String {
    let defaults = json!({"sort_column": "menu_order, post_title", "menu_id": "", "menu_class": "menu", "container": "div", "echo": true,
        "link_before": "", "link_after": "", "before": "<ul>", "after": "</ul>", "item_spacing": "discard", "walker": ""});
    let mut a = crate::util::to_map(&rf_core::util::wp_parse_args(args, &defaults));
    if !matches!(a.get("item_spacing"), Some(Value::String(s)) if s == "preserve" || s == "discard")
    {
        a.insert("item_spacing".into(), json!("discard"));
    }
    let n = if get_s(&a, "item_spacing") == "preserve" {
        "\n"
    } else {
        ""
    };
    let mut a = crate::util::to_map(&apply_filters(
        ctx,
        "wp_page_menu_args",
        Value::Object(a),
        &[],
    ));
    let mut menu = String::new();
    let mut list_args = a.clone();
    if !empty_key(&a, "show_home") {
        let sh = get(&a, "show_home");
        let text = if sh == json!(true) || sh == json!("1") || sh == json!(1) {
            __(ctx, "Home", "default")
        } else {
            vs(&sh)
        };
        let class = if c::is_front_page(ctx) && !c::is_paged(ctx) {
            "class=\"current_page_item\""
        } else {
            ""
        };
        menu.push_str(&format!(
            "<li {class}><a href=\"{}\">{}{text}{}</a></li>",
            esc_url(ctx, &rf_core::links::home_url(ctx, "/")),
            get_s(&a, "link_before"),
            get_s(&a, "link_after")
        ));
        if get_option_str(ctx, "show_on_front") == "page" {
            let mut ex = if empty_key(&list_args, "exclude") {
                String::new()
            } else {
                format!("{},", get_s(&list_args, "exclude"))
            };
            ex.push_str(&vs(&get_option(ctx, "page_on_front")));
            list_args.insert("exclude".into(), json!(ex));
        }
    }
    list_args.insert("echo".into(), json!(false));
    list_args.insert("title_li".into(), json!(""));
    menu.push_str(&wp_list_pages(ctx, &Value::Object(list_args)));
    let mut container = rf_formatting::sanitize::sanitize_text_field(ctx, &get_s(&a, "container"));
    if container.is_empty() || container == "0" {
        container = "div".into();
    }
    if !menu.is_empty() {
        if get_s(&a, "fallback_cb") == "wp_page_menu" && container != "ul" {
            a.insert("before".into(), json!(format!("<ul>{n}")));
            a.insert("after".into(), json!("</ul>"));
        }
        menu = format!("{}{menu}{}", get_s(&a, "before"), get_s(&a, "after"));
    }
    let mut attrs = String::new();
    if !empty_key(&a, "menu_id") {
        attrs.push_str(&format!(" id=\"{}\"", esc_attr(ctx, &get_s(&a, "menu_id"))));
    }
    if !empty_key(&a, "menu_class") {
        attrs.push_str(&format!(
            " class=\"{}\"",
            esc_attr(ctx, &get_s(&a, "menu_class"))
        ));
    }
    let menu = format!("<{container}{attrs}>{menu}</{container}>{n}");
    let menu = apply_filters_str(ctx, "wp_page_menu", menu, &[Value::Object(a.clone())]);
    if truthy(&get(&a, "echo")) {
        ctx.echo(&menu);
    }
    menu
}

/// `wp_get_attachment_link( $post, $size, $permalink, $icon, $text, $attr )`.
pub fn wp_get_attachment_link(
    ctx: &Ctx,
    post_id: u64,
    size: &str,
    permalink: bool,
    icon: bool,
    text: &str,
    attr: &Value,
) -> String {
    let Some(p) = post_by_id(ctx, post_id) else {
        return __(ctx, "Missing Attachment", "default");
    };
    let url = rf_models::attachments::wp_get_attachment_url(ctx, p.id)
        .ok()
        .flatten();
    let Some(mut url) = url.filter(|_| p.post_type == "attachment") else {
        return __(ctx, "Missing Attachment", "default");
    };
    if permalink {
        url = crate::links::get_permalink(ctx, &p);
    }
    let mut link_text = if !text.is_empty() {
        text.to_string()
    } else if !size.is_empty() && size != "none" {
        theme(ctx).wp_get_attachment_image(ctx, p.id, size, icon, attr)
    } else {
        String::new()
    };
    if link_text.trim().is_empty() {
        link_text = p.post_title.clone();
    }
    if link_text.trim().is_empty() {
        let file = rf_models::attachments::get_attached_file(ctx, p.id, false)
            .ok()
            .flatten()
            .unwrap_or_default();
        let base = rf_formatting::phpfn::basename(&file, "");
        let stem = match base.rfind('.') {
            Some(i) => base[..i].to_string(),
            None => base,
        };
        link_text = esc_html(ctx, &stem);
    }
    let atts = apply_filters(
        ctx,
        "wp_get_attachment_link_attributes",
        json!({"href": url}),
        &[json!(p.id)],
    );
    let mut la = String::new();
    for (k, v) in crate::util::entries(&atts) {
        let val = if k == "href" {
            esc_url(ctx, &vs(&v))
        } else {
            esc_attr(ctx, &vs(&v))
        };
        la.push_str(&format!(" {}='{val}'", esc_attr(ctx, &k)));
    }
    let html = format!("<a{la}>{link_text}</a>");
    apply_filters_str(
        ctx,
        "wp_get_attachment_link",
        html,
        &[
            json!(post_id),
            json!(size),
            json!(permalink),
            json!(icon),
            json!(text),
            attr.clone(),
        ],
    )
}

/// `the_attachment_link( $post, $fullsize, $deprecated, $permalink )`.
pub fn the_attachment_link(ctx: &Ctx, post_id: u64, fullsize: bool, permalink: bool) {
    let s = wp_get_attachment_link(
        ctx,
        post_id,
        if fullsize { "full" } else { "thumbnail" },
        permalink,
        false,
        "",
        &json!(""),
    );
    ctx.echo(&s);
}

/// `prepend_attachment( $content )` (default `the_content` filter).
pub fn prepend_attachment(ctx: &Ctx, content: &str) -> String {
    let Some(p) = global_post(ctx) else {
        return content.to_string();
    };
    if p.post_type != "attachment" {
        return content.to_string();
    }
    let t = theme(ctx);
    let url = rf_models::attachments::wp_get_attachment_url(ctx, p.id)
        .ok()
        .flatten()
        .unwrap_or_default();
    let html = if rf_models::attachments::wp_attachment_is(ctx, "video", p.id).unwrap_or(false) {
        let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, p.id, false)
            .ok()
            .flatten()
            .unwrap_or_default();
        let mut atts = Map::new();
        atts.insert("src".into(), json!(url));
        if !empty_key(&meta, "width") && !empty_key(&meta, "height") {
            atts.insert("width".into(), json!(value_intval(&get(&meta, "width"))));
            atts.insert("height".into(), json!(value_intval(&get(&meta, "height"))));
        }
        if rf_models::attachments::has_post_thumbnail(ctx, p.id).unwrap_or(false)
            && let Some(tid) = rf_models::attachments::get_post_thumbnail_id(ctx, p.id)
                .ok()
                .flatten()
        {
            atts.insert(
                "poster".into(),
                json!(
                    rf_models::attachments::wp_get_attachment_url(ctx, tid as u64)
                        .ok()
                        .flatten()
                        .unwrap_or_default()
                ),
            );
        }
        t.wp_video_shortcode(ctx, &Value::Object(atts))
    } else if rf_models::attachments::wp_attachment_is(ctx, "audio", p.id).unwrap_or(false) {
        t.wp_audio_shortcode(ctx, &json!({"src": url}))
    } else {
        format!(
            "<p class=\"attachment\">{}</p>",
            wp_get_attachment_link(ctx, 0, "medium", false, false, "", &json!(""))
        )
    };
    let html = apply_filters_str(ctx, "prepend_attachment", html, &[]);
    format!("{html}\n{content}")
}

/// `get_the_password_form( $post )`.
pub fn get_the_password_form(ctx: &Ctx, post: Option<&Post>) -> String {
    let p = resolve_post(ctx, post);
    let pid = p.as_ref().map(|p| p.id).unwrap_or(0);
    let field_id = format!("pwbox-{}", if pid == 0 { rand_id() } else { pid });
    let (mut invalid, mut invalid_html, mut aria, mut class) =
        (String::new(), String::new(), String::new(), String::new());
    let cookie = format!(
        "wp-postpass_{}",
        rf_auth::constants::cookie_constants(ctx).cookiehash
    );
    if pid != 0
        && rf_auth::nonces::wp_get_raw_referer(ctx).as_deref()
            == crate::links::get_permalink_by_id(ctx, pid).as_deref()
        && ctx.req.cookies.contains_key(&cookie)
    {
        invalid = apply_filters_str(
            ctx,
            "the_password_form_incorrect_password",
            __(ctx, "Invalid password.", "default"),
            &[p.as_ref().map(Post::to_value).unwrap_or(Value::Null)],
        );
        invalid_html = format!(
            "<div class=\"post-password-form-invalid-password\" role=\"alert\"><p id=\"error-{field_id}\">{invalid}</p></div>"
        );
        aria = format!(" aria-describedby=\"error-{field_id}\"");
        class = " password-form-error".into();
    }
    let redirect_field = if pid != 0 {
        format!(
            "<input type=\"hidden\" name=\"redirect_to\" value=\"{}\" />",
            esc_attr(
                ctx,
                &crate::links::get_permalink_by_id(ctx, pid).unwrap_or_default()
            )
        )
    } else {
        String::new()
    };
    let t = theme(ctx);
    let (button_class, wo, wc) = if t.wp_is_block_theme(ctx) {
        t.enqueue_registered_style(ctx, "wp-block-button");
        (
            " class=\"wp-block-button__link wp-element-button\"".to_string(),
            "<span class=\"wp-block-button\">",
            "</span>",
        )
    } else {
        (String::new(), "", "")
    };
    let output = format!(
        "<form action=\"{}\" class=\"post-password-form{class}\" method=\"post\">{redirect_field}{invalid_html}\n\t<p>{}</p>\n\t<p><label for=\"{field_id}\">{} <input name=\"post_password\" id=\"{field_id}\" type=\"password\" spellcheck=\"false\" required size=\"20\"{aria} /></label> {wo}<input type=\"submit\" name=\"Submit\"{button_class} value=\"{}\" />{wc}</p></form>\n\t",
        esc_url(
            ctx,
            &rf_core::links::site_url_scheme(
                ctx,
                "wp-login.php?action=postpass",
                Some("login_post")
            )
        ),
        __(
            ctx,
            "This content is password-protected. To view it, please enter the password below.",
            "default"
        ),
        __(ctx, "Password:", "default"),
        rf_l10n::esc_attr_x(ctx, "Enter", "post password form", "default"),
    );
    apply_filters_str(
        ctx,
        "the_password_form",
        output,
        &[
            p.as_ref().map(Post::to_value).unwrap_or(Value::Null),
            json!(invalid),
        ],
    )
}

fn rand_id() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64 % 4_294_967_295)
        .unwrap_or(1)
}

/// `is_page_template( $template )`.
pub fn is_page_template(ctx: &Ctx, template: &Value) -> bool {
    if !c::is_singular(ctx, c::NO_ARG) {
        return false;
    }
    let qid = c::get_queried_object_id(ctx);
    let pt = post_by_id(ctx, qid.max(0) as u64)
        .filter(|_| qid > 0)
        .map(|p| crate::template::get_page_template_slug(ctx, &p))
        .unwrap_or_default();
    if empty(template) {
        return !pt.is_empty() && pt != "0";
    }
    if let Value::String(t) = template
        && *t == pt
    {
        return true;
    }
    if is_array(template) {
        let l: Vec<String> = arr(template)
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if (l.iter().any(|x| x == "default") && pt.is_empty()) || l.contains(&pt) {
            return true;
        }
    }
    *template == json!("default") && pt.is_empty()
}

/// `get_post_parent( $post )`.
pub fn get_post_parent(ctx: &Ctx, post: Option<&Post>) -> Option<Post> {
    let p = resolve_post(ctx, post)?;
    if p.post_parent == 0 {
        return None;
    }
    rf_models::posts::get_post(ctx, p.post_parent)
        .ok()
        .flatten()
}

/// `has_post_parent( $post )`.
pub fn has_post_parent(ctx: &Ctx, post: Option<&Post>) -> bool {
    get_post_parent(ctx, post).is_some()
}

/// `wp_post_revision_title( $revision, $link )` (`None` = false).
pub fn wp_post_revision_title(ctx: &Ctx, revision_id: u64, link: bool) -> Option<String> {
    let r = rf_models::posts::get_post(ctx, revision_id)
        .ok()
        .flatten()?;
    if !["post", "page", "revision"].contains(&r.post_type.as_str()) {
        return None;
    }
    let datef = rf_l10n::_x(ctx, "F j, Y @ H:i:s", "revision date format", "default");
    let ts = rf_l10n::strtotime(&r.post_modified, 0);
    let mut date = rf_l10n::date_i18n(ctx, &datef, ts, false);
    if let Some(edit) = theme(ctx).get_edit_post_link(ctx, r.id)
        && !edit.is_empty()
        && link
        && rf_models::capabilities::current_user_can(ctx, "edit_post", &[json!(r.id)])
    {
        date = format!("<a href='{edit}'>{date}</a>");
    }
    let is_rev = rf_models::revisions::wp_is_post_revision(ctx, r.id)
        .ok()
        .flatten()
        .is_some();
    if !is_rev {
        date = sprintf(&__(ctx, "%s [Current Revision]", "default"), &[&date]);
    } else if rf_models::revisions::wp_is_post_autosave(ctx, r.id)
        .ok()
        .flatten()
        .is_some()
    {
        date = sprintf(&__(ctx, "%s [Autosave]", "default"), &[&date]);
    }
    Some(date)
}

/// `wp_post_revision_title_expanded( $revision, $link )` (`None` = false).
pub fn wp_post_revision_title_expanded(ctx: &Ctx, revision_id: u64, link: bool) -> Option<String> {
    let r = rf_models::posts::get_post(ctx, revision_id)
        .ok()
        .flatten()?;
    if !["post", "page", "revision"].contains(&r.post_type.as_str()) {
        return None;
    }
    let author = crate::author_template::get_the_author_meta(ctx, "display_name", r.post_author);
    let datef = rf_l10n::_x(ctx, "F j, Y @ H:i:s", "revision date format", "default");
    let gravatar = theme(ctx).get_avatar(ctx, r.post_author, 24);
    let ts = rf_l10n::strtotime(&r.post_modified, 0);
    let mut date = rf_l10n::date_i18n(ctx, &datef, ts, false);
    if let Some(edit) = theme(ctx).get_edit_post_link(ctx, r.id)
        && !edit.is_empty()
        && link
        && rf_models::capabilities::current_user_can(ctx, "edit_post", &[json!(r.id)])
    {
        date = format!("<a href='{edit}'>{date}</a>");
    }
    let gmt = rf_l10n::strtotime(&format!("{} UTC", r.post_modified_gmt), 0).unwrap_or(0);
    let ago = rf_formatting::text::human_time_diff(ctx, gmt, None);
    let mut s = sprintf(
        &__(ctx, "%1$s %2$s, %3$s ago (%4$s)", "default"),
        &[&gravatar, &author, &ago, &date],
    );
    if rf_models::revisions::wp_is_post_revision(ctx, r.id)
        .ok()
        .flatten()
        .is_none()
    {
        s = sprintf(&__(ctx, "%s [Current Revision]", "default"), &[&s]);
    } else if rf_models::revisions::wp_is_post_autosave(ctx, r.id)
        .ok()
        .flatten()
        .is_some()
    {
        s = sprintf(&__(ctx, "%s [Autosave]", "default"), &[&s]);
    }
    Some(apply_filters_str(
        ctx,
        "wp_post_revision_title_expanded",
        s,
        &[r.to_value(), json!(link)],
    ))
}

/// `wp_list_post_revisions( $post, $type )` (echoes).
pub fn wp_list_post_revisions(ctx: &Ctx, post: Option<&Post>, type_: &str) {
    let Some(p) = resolve_post(ctx, post) else {
        return;
    };
    let revs =
        rf_models::revisions::wp_get_post_revisions(ctx, p.id, &json!({})).unwrap_or_default();
    if revs.is_empty() {
        return;
    }
    let mut rows = String::new();
    for (_, r) in revs {
        if !rf_models::capabilities::current_user_can(ctx, "read_post", &[json!(r.id)]) {
            continue;
        }
        let is_auto = rf_models::revisions::wp_is_post_autosave(ctx, r.id)
            .ok()
            .flatten()
            .is_some();
        if (type_ == "revision" && is_auto) || (type_ == "autosave" && !is_auto) {
            continue;
        }
        rows.push_str(&format!(
            "\t<li>{}</li>\n",
            wp_post_revision_title_expanded(ctx, r.id, true).unwrap_or_default()
        ));
    }
    ctx.echo(&format!(
        "<div class='hide-if-js'><p>{}</p></div>\n",
        __(
            ctx,
            "JavaScript must be enabled to use this feature.",
            "default"
        )
    ));
    ctx.echo("<ul class='post-revisions hide-if-no-js'>\n");
    ctx.echo(&rows);
    ctx.echo("</ul>");
}
