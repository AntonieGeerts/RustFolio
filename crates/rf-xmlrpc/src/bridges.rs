//! Pluggable slots for functionality owned by sibling (wave-2) crates.
//!
//! The integrator installs the real implementations at boot:
//!
//! ```ignore
//! let br = b.registry::<rf_xmlrpc::XmlrpcBridges>();
//! br.url_to_postid = Some(Arc::new(|ctx, url| rf_rewrite::url_to_postid(ctx, url)));
//! br.wp_upload_bits = Some(Arc::new(|ctx, name, bits| rf_media::wp_upload_bits(ctx, name, bits)));
//! ```
//!
//! Every slot has a fallback that is exact for a site with plain permalinks (the
//! reference install), so the crate is fully usable on its own.

use crate::compat::{self, UploadResult};
use crate::http::{HttpArgs, HttpResponse};
use indexmap::IndexMap;
use rf_core::hooks::apply_filters_str;
use rf_core::{Ctx, Value, WpError};
use rf_models::{Comment, Post, Term};
use serde_json::json;
use std::sync::Arc;

type F<A> = Option<Arc<A>>;

/// Slots for sibling-crate functionality (see the module docs).
#[derive(Clone, Default)]
#[allow(clippy::type_complexity)]
pub struct XmlrpcBridges {
    /// `url_to_postid( $url )` (rf-rewrite). Fallback: `?p=` / `?page_id=` /
    /// `?attachment_id=` and the static front page (what WordPress does without rewrite rules).
    pub url_to_postid: F<dyn Fn(&Ctx, &str) -> u64 + Send + Sync>,
    /// `get_comment_link( $comment )` (rf-query / comment-template.php). Fallback: the
    /// WordPress algorithm on top of `get_permalink()`.
    pub get_comment_link: F<dyn Fn(&Ctx, &Comment) -> String + Send + Sync>,
    /// `get_the_title( $post_id )` (rf-query). Fallback: local port of post-template.php.
    pub get_the_title: F<dyn Fn(&Ctx, u64) -> String + Send + Sync>,
    /// `get_term_link( $term )` (rf-rewrite). Fallback: plain links (`?cat=ID`, `?tag=slug`,
    /// `?taxonomy=tax&term=slug`).
    pub get_term_link: F<dyn Fn(&Ctx, &Term) -> String + Send + Sync>,
    /// `get_term_feed_link( $term_id, $taxonomy, $feed )` (rf-rewrite). Fallback: plain links.
    pub get_term_feed_link: F<dyn Fn(&Ctx, &Term, &str) -> String + Send + Sync>,
    /// `get_feed_link( $feed )` (rf-rewrite) — used for `get_bloginfo( 'rss2_url' )`.
    pub get_feed_link: F<dyn Fn(&Ctx, &str) -> String + Send + Sync>,
    /// `get_page_templates()` → template name => file (rf-theme). Fallback: theme-file
    /// headers and block-theme `customTemplates` (no database templates).
    pub get_page_templates: F<dyn Fn(&Ctx) -> IndexMap<String, String> + Send + Sync>,
    /// `get_theme_support( $feature )` (rf-theme). Fallback: rf-themejson's theme environment.
    pub get_theme_support: F<dyn Fn(&Ctx, &str) -> Value + Send + Sync>,
    /// `wp_upload_bits( $name, null, $bits )` (rf-media). Fallback: a local port.
    pub wp_upload_bits: F<dyn Fn(&Ctx, &str, &[u8]) -> UploadResult + Send + Sync>,
    /// `wp_generate_attachment_metadata( $attachment_id, $file )` (rf-media). Fallback:
    /// `array( 'filesize' => wp_filesize( $file ) )` (no image sub-sizes / media metadata).
    pub wp_generate_attachment_metadata: F<dyn Fn(&Ctx, u64, &str) -> Value + Send + Sync>,
    /// The HTTP transport used by `wp_safe_remote_*()` after `pre_http_request`. Fallback: ureq.
    pub http_transport:
        F<dyn Fn(&Ctx, &str, &HttpArgs) -> Result<HttpResponse, WpError> + Send + Sync>,
}

fn bridges(ctx: &Ctx) -> Option<&XmlrpcBridges> {
    ctx.reg::<XmlrpcBridges>()
}

/// `url_to_postid( $url )`.
pub fn url_to_postid(ctx: &Ctx, url: &str) -> u64 {
    if let Some(f) = bridges(ctx).and_then(|b| b.url_to_postid.clone()) {
        return f(ctx, url);
    }
    compat::url_to_postid_plain(ctx, url)
}

/// `get_comment_link( $comment )`.
pub fn get_comment_link(ctx: &Ctx, comment: &Comment) -> String {
    if let Some(f) = bridges(ctx).and_then(|b| b.get_comment_link.clone()) {
        return f(ctx, comment);
    }
    compat::get_comment_link_fallback(ctx, comment)
}

/// `get_the_title( $post_id )`.
pub fn get_the_title(ctx: &Ctx, post_id: u64) -> String {
    if let Some(f) = bridges(ctx).and_then(|b| b.get_the_title.clone()) {
        return f(ctx, post_id);
    }
    compat::get_the_title(ctx, post_id)
}

/// `get_term_link( $term )` (with the `term_link` / `category_link` / `tag_link` filters
/// in the fallback).
pub fn get_term_link(ctx: &Ctx, term: &Term) -> String {
    if let Some(f) = bridges(ctx).and_then(|b| b.get_term_link.clone()) {
        return f(ctx, term);
    }
    let home = |p: &str| rf_core::links::home_url(ctx, p);
    let mut link = match term.taxonomy.as_str() {
        "category" => home(&format!("?cat={}", term.term_id)),
        "post_tag" => home(&format!("?tag={}", term.slug)),
        tax => {
            let qv = rf_models::taxonomies::get_taxonomy(ctx, tax)
                .map(|t| t.query_var.clone())
                .unwrap_or(Value::Bool(false));
            if rf_core::php::truthy(&qv) {
                home(&format!(
                    "?{}={}",
                    rf_core::php::to_php_string(&qv),
                    term.slug
                ))
            } else {
                home(&format!("?taxonomy={}&term={}", tax, term.slug))
            }
        }
    };
    let tv = term_value(term);
    if term.taxonomy == "post_tag" {
        link = apply_filters_str(ctx, "tag_link", link, &[json!(term.term_id)]);
    } else if term.taxonomy == "category" {
        link = apply_filters_str(ctx, "category_link", link, &[json!(term.term_id)]);
    }
    apply_filters_str(ctx, "term_link", link, &[tv, json!(term.taxonomy)])
}

/// `get_term_feed_link( $term_id, $taxonomy, $feed )` (`get_category_feed_link()` /
/// `get_tag_feed_link()`).
pub fn get_term_feed_link(ctx: &Ctx, term: &Term, feed: &str) -> String {
    if let Some(f) = bridges(ctx).and_then(|b| b.get_term_feed_link.clone()) {
        return f(ctx, term, feed);
    }
    let feed = if feed.is_empty() { "rss2" } else { feed };
    let home = |p: &str| rf_core::links::home_url(ctx, p);
    let link = match term.taxonomy.as_str() {
        "category" => home(&format!("?feed={feed}&amp;cat={}", term.term_id)),
        "post_tag" => home(&format!("?feed={feed}&amp;tag={}", term.slug)),
        tax => {
            let qv = rf_models::taxonomies::get_taxonomy(ctx, tax)
                .map(|t| t.query_var.clone())
                .unwrap_or(Value::Bool(false));
            home(&format!(
                "?feed={feed}&amp;{}={}",
                rf_core::php::to_php_string(&qv),
                term.slug
            ))
        }
    };
    match term.taxonomy.as_str() {
        "category" => apply_filters_str(ctx, "category_feed_link", link, &[json!(feed)]),
        "post_tag" => apply_filters_str(ctx, "tag_feed_link", link, &[json!(feed)]),
        _ => apply_filters_str(
            ctx,
            "taxonomy_feed_link",
            link,
            &[json!(feed), json!(term.taxonomy)],
        ),
    }
}

/// `get_feed_link( $feed )`.
pub fn get_feed_link(ctx: &Ctx, feed: &str) -> String {
    if let Some(f) = bridges(ctx).and_then(|b| b.get_feed_link.clone()) {
        return f(ctx, feed);
    }
    let link = rf_core::links::home_url(ctx, &format!("?feed={feed}"));
    apply_filters_str(ctx, "feed_link", link, &[json!(feed)])
}

/// `get_page_templates()` (template name => file).
pub fn get_page_templates(ctx: &Ctx) -> IndexMap<String, String> {
    match bridges(ctx).and_then(|b| b.get_page_templates.clone()) {
        Some(f) => f(ctx),
        None => page_templates_fallback(ctx),
    }
}

/// Fallback of [`get_page_templates`]: `WP_Theme::get_post_templates()['page']` from the
/// theme files (`Template Name:` headers of the top-level PHP files of the stylesheet and
/// template directories) and, for block themes, the custom templates of `theme.json` that
/// have a `templates/{slug}.html` file and apply to pages. Custom templates saved in the
/// database (`wp_template` posts) and theme-header translations are not covered (rf-theme).
/// Filtered through `theme_page_templates`.
fn page_templates_fallback(ctx: &Ctx) -> IndexMap<String, String> {
    use rf_themejson::theme_env;
    static HEADER: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"(?mi)^(?:[ \t]*<\?php)?[ \t/*#@]*Template Name:(.*)$").expect("static")
    });
    static POST_TYPE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"(?mi)^(?:[ \t]*<\?php)?[ \t/*#@]*Template Post Type:(.*)$")
            .expect("static")
    });
    static CLEANUP: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"\s*(?:\*/|\?>).*").expect("static"));
    let header = |re: &regex::Regex, src: &str| -> String {
        re.captures(src)
            .map(|c| CLEANUP.replace(c[1].trim(), "").trim().to_string())
            .unwrap_or_default()
    };
    // file => name (WP_Theme::get_post_templates()['page']); the child theme wins.
    let mut files: IndexMap<String, String> = IndexMap::new();
    let mut dirs = vec![theme_env::get_stylesheet_directory(ctx)];
    let parent = theme_env::get_template_directory(ctx);
    if parent != dirs[0] {
        dirs.push(parent);
    }
    for dir in &dirs {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut entries: Vec<_> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "php"))
            .collect();
        entries.sort();
        for path in entries {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let src = String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]).replace('\r', "\n");
            let name = header(&HEADER, &src);
            if name.is_empty() {
                continue;
            }
            let types = header(&POST_TYPE, &src);
            let is_page = types.is_empty()
                || types
                    .split(',')
                    .any(|t| rf_formatting::sanitize::sanitize_key(ctx, t) == "page");
            let file_name = path
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            if is_page && !files.contains_key(&file_name) {
                let file = path
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default();
                files.insert(file, name);
            }
        }
    }
    if theme_env::wp_is_block_theme(ctx) {
        for (slug, info) in rf_themejson::global_styles::wp_get_theme_data_custom_templates(ctx) {
            let exists = dirs
                .iter()
                .any(|d| d.join("templates").join(format!("{slug}.html")).is_file());
            let applies = info
                .get("postTypes")
                .and_then(Value::as_array)
                .is_none_or(|a| a.iter().any(|t| t == "page"));
            if exists && applies {
                let title = info
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                files.insert(slug, title);
            }
        }
    }
    let filtered = rf_core::hooks::apply_filters(
        ctx,
        "theme_page_templates",
        Value::Object(
            files
                .into_iter()
                .map(|(k, v)| (k, Value::from(v)))
                .collect(),
        ),
        &[Value::Null, Value::Null, json!("page")],
    );
    // array_flip(): name => file.
    let mut out = IndexMap::new();
    if let Value::Object(m) = filtered {
        for (file, name) in m {
            out.insert(crate::php::to_str(&name), file);
        }
    }
    out
}

/// `get_theme_support( $feature )` (rf-theme). Fallback: rf-themejson's theme environment.
pub fn get_theme_support(ctx: &Ctx, feature: &str) -> Value {
    match bridges(ctx).and_then(|b| b.get_theme_support.clone()) {
        Some(f) => f(ctx, feature),
        None => rf_themejson::theme_env::get_theme_support(ctx, feature),
    }
}

/// `current_theme_supports( $feature )` (rf-models' bridge, fed by rf-theme).
pub fn current_theme_supports(ctx: &Ctx, feature: &str) -> bool {
    rf_models::posts::insert::current_theme_supports(ctx, feature, &[])
}

/// `wp_upload_bits( $name, null, $bits )`.
pub fn wp_upload_bits(ctx: &Ctx, name: &str, bits: &[u8]) -> UploadResult {
    if let Some(f) = bridges(ctx).and_then(|b| b.wp_upload_bits.clone()) {
        return f(ctx, name, bits);
    }
    compat::wp_upload_bits_fallback(ctx, name, bits)
}

/// `wp_generate_attachment_metadata( $attachment_id, $file )`.
pub fn wp_generate_attachment_metadata(ctx: &Ctx, attachment_id: u64, file: &str) -> Value {
    if let Some(f) = bridges(ctx).and_then(|b| b.wp_generate_attachment_metadata.clone()) {
        return f(ctx, attachment_id, file);
    }
    // No image sub-sizes / audio-video metadata without rf-media; core still records the
    // file size of every attachment.
    let mut meta = json!([]);
    if std::path::Path::new(file).is_file() {
        let pre =
            rf_core::hooks::apply_filters(ctx, "pre_wp_filesize", Value::Null, &[json!(file)]);
        let size = if pre.is_null() {
            let size = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
            crate::php::int_cast(&rf_core::hooks::apply_filters(
                ctx,
                "wp_filesize",
                json!(size),
                &[json!(file)],
            ))
        } else {
            crate::php::int_cast(&pre)
        };
        meta = json!({"filesize": size});
    }
    rf_core::hooks::apply_filters(
        ctx,
        "wp_generate_attachment_metadata",
        meta,
        &[json!(attachment_id), json!("create")],
    )
}

/// `get_permalink( $post )` (rf-models' bridge, fed by rf-rewrite).
///
/// Without the rf-models `ContentBridges::get_permalink` slot, built-in post types other
/// than pages and attachments (`post`, `revision`, `wp_block`, …) get the plain
/// `?p=ID` link like `get_permalink()` (rf-models' fallback treats all non-`post` types as
/// custom post types).
pub fn get_permalink(ctx: &Ctx, post: &Post) -> String {
    let bridged = ctx
        .reg::<rf_models::posts::insert::ContentBridges>()
        .and_then(|b| b.get_permalink)
        .is_some();
    if !bridged && !matches!(post.post_type.as_str(), "page" | "attachment") {
        let builtin = rf_models::post_types::get_post_type_object(ctx, &post.post_type)
            .is_none_or(|pt| pt.builtin);
        if builtin {
            let link = rf_core::links::home_url(ctx, &format!("?p={}", post.id));
            return apply_filters_str(ctx, "post_link", link, &[post.to_value(), json!(false)]);
        }
    }
    rf_models::posts::insert::get_permalink(ctx, post).unwrap_or_default()
}

/// `get_permalink( $post_id )`; `false` (empty string) for a missing post.
pub fn get_permalink_id(ctx: &Ctx, post_id: u64) -> Option<String> {
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten()?;
    Some(get_permalink(ctx, &post))
}

/// A `WP_Term` as the PHP object (`get_object_vars()` order).
pub fn term_value(t: &Term) -> Value {
    json!({
        "term_id": t.term_id,
        "name": t.name,
        "slug": t.slug,
        "term_group": t.term_group,
        "term_taxonomy_id": t.term_taxonomy_id,
        "taxonomy": t.taxonomy,
        "description": t.description,
        "parent": t.parent,
        "count": t.count,
        "filter": t.filter,
    })
}
