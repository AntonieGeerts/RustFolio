//! wp-includes/template.php (template hierarchy) and the selection part of
//! wp-includes/template-loader.php.
//!
//! Locating files is delegated to the pluggable [`TemplateResolver`] (the theme crate
//! implements `locate_template()` / `locate_block_template()`); the default resolver finds
//! nothing, so every `get_*_template()` returns `""` unless a `{type}_template` filter or a
//! resolver provides a path.

use crate::conditionals as c;
use crate::query::QueriedObject;
use crate::util::{arr, vs};
use rf_core::hooks::{apply_filters, do_action, remove_filter};
use rf_core::{AppBuilder, Ctx, Value, json};
use std::sync::Arc;

/// Locates template files (`locate_template()` + `locate_block_template()`).
pub trait TemplateResolver: Send + Sync {
    /// `locate_template( $template_names )`: the first existing file, or `""`.
    fn locate_template(&self, _ctx: &Ctx, _template_names: &[String]) -> String {
        String::new()
    }
    /// `locate_block_template( $template, $type, $templates )`.
    fn locate_block_template(
        &self,
        _ctx: &Ctx,
        template: &str,
        _type: &str,
        _templates: &[String],
    ) -> String {
        template.to_string()
    }
    /// Renders a located classic template file (what `require $template` does in PHP),
    /// echoing into `ctx`. Used for templates rf-query includes itself (`searchform.php`
    /// in `get_search_form()`). Default: renders nothing.
    fn render_template(&self, _ctx: &Ctx, _path: &str, _args: &Value) {}
    /// `get_page_template_slug( $post )` override (default: `_wp_page_template` meta).
    fn page_template_slug(&self, ctx: &Ctx, post: &rf_models::Post) -> String {
        get_page_template_slug(ctx, post)
    }
}

/// The default resolver (no theme files).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoTemplates;
impl TemplateResolver for NoTemplates {}

/// Boot registry holding the active resolver.
#[derive(Clone)]
pub struct TemplateRegistry {
    pub resolver: Arc<dyn TemplateResolver>,
}

impl Default for TemplateRegistry {
    fn default() -> Self {
        TemplateRegistry {
            resolver: Arc::new(NoTemplates),
        }
    }
}

/// Install a template resolver (boot time).
pub fn set_template_resolver(b: &mut AppBuilder, r: Arc<dyn TemplateResolver>) {
    b.registry::<TemplateRegistry>().resolver = r;
}

pub(crate) fn resolver(ctx: &Ctx) -> Arc<dyn TemplateResolver> {
    ctx.reg::<TemplateRegistry>()
        .map(|r| r.resolver.clone())
        .unwrap_or_else(|| Arc::new(NoTemplates))
}

/// `get_page_template_slug( $post )` (meta `_wp_page_template`, `''` for `default`).
pub fn get_page_template_slug(ctx: &Ctx, post: &rf_models::Post) -> String {
    let t = vs(
        &rf_models::meta::get_post_meta(ctx, post.id, "_wp_page_template", true)
            .unwrap_or(Value::Null),
    );
    if t.is_empty() || t == "default" {
        String::new()
    } else {
        t
    }
}

/// `validate_file( $file ) === 0`.
pub fn validate_file_ok(file: &str) -> bool {
    if file.is_empty() {
        return true;
    }
    if file == "../"
        || file.matches("../").count() > 1
        || (file.contains("../") && !file.ends_with("../"))
    {
        return false;
    }
    file.as_bytes().get(1) != Some(&b':')
}

/// `get_query_template( $type, $templates )`: runs `{type}_template_hierarchy`, the
/// resolver and `{type}_template`.
pub fn get_query_template(ctx: &Ctx, type_: &str, templates: &[String]) -> String {
    let type_: String = type_
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
        .collect();
    let templates: Vec<String> = if templates.is_empty() {
        vec![format!("{type_}.php")]
    } else {
        templates.to_vec()
    };
    let templates: Vec<String> = arr(&apply_filters(
        ctx,
        &format!("{type_}_template_hierarchy"),
        json!(templates),
        &[],
    ))
    .iter()
    .map(vs)
    .collect();
    let r = resolver(ctx);
    let template = r.locate_template(ctx, &templates);
    let template = r.locate_block_template(ctx, &template, &type_, &templates);
    vs(&apply_filters(
        ctx,
        &format!("{type_}_template"),
        json!(template),
        &[json!(type_), json!(templates)],
    ))
}

/// The candidate list of every `get_*_template()` (what goes into
/// `{type}_template_hierarchy`), without locating anything. `type_` is the template type
/// (`index`, `404`, `archive`, `author`, `category`, `tag`, `taxonomy`, `date`, `home`,
/// `frontpage`, `privacypolicy`, `page`, `search`, `single`, `embed`, `singular`,
/// `attachment`). `None` for `post_type_archive` without archive.
pub fn template_hierarchy(ctx: &Ctx, type_: &str) -> Vec<String> {
    let qo = c::get_queried_object(ctx);
    let s = |x: &str| x.to_string();
    match type_ {
        "archive" => {
            let pts: Vec<String> = arr(&c::get_query_var(ctx, "post_type", json!("")))
                .iter()
                .filter(|v| rf_core::php::truthy(v))
                .map(vs)
                .collect();
            let mut t = Vec::new();
            if pts.len() == 1 {
                t.push(format!("archive-{}.php", pts[0]));
            }
            t.push(s("archive.php"));
            t
        }
        "author" => {
            let mut t = Vec::new();
            if let Some(QueriedObject::User(u)) = &qo {
                t.push(format!("author-{}.php", u.user_nicename));
                t.push(format!("author-{}.php", u.id));
            }
            t.push(s("author.php"));
            t
        }
        "category" | "tag" => {
            let mut t = Vec::new();
            if let Some(QueriedObject::Term(term)) = &qo
                && !term.slug.is_empty()
                && term.slug != "0"
            {
                let dec = rf_core::util::urldecode(&term.slug);
                if dec != term.slug {
                    t.push(format!("{type_}-{dec}.php"));
                }
                t.push(format!("{type_}-{}.php", term.slug));
                t.push(format!("{type_}-{}.php", term.term_id));
            }
            t.push(format!("{type_}.php"));
            t
        }
        "taxonomy" => {
            let mut t = Vec::new();
            if let Some(QueriedObject::Term(term)) = &qo
                && !term.slug.is_empty()
                && term.slug != "0"
            {
                let tax = &term.taxonomy;
                let dec = rf_core::util::urldecode(&term.slug);
                if dec != term.slug {
                    t.push(format!("taxonomy-{tax}-{dec}.php"));
                }
                t.push(format!("taxonomy-{tax}-{}.php", term.slug));
                t.push(format!("taxonomy-{tax}-{}.php", term.term_id));
                t.push(format!("taxonomy-{tax}.php"));
            }
            t.push(s("taxonomy.php"));
            t
        }
        "home" => vec![s("home.php"), s("index.php")],
        "frontpage" => vec![s("front-page.php")],
        "privacypolicy" => vec![s("privacy-policy.php")],
        "page" => {
            let id = c::get_queried_object_id(ctx);
            let qpost = qo.as_ref().and_then(|o| o.as_post().cloned());
            let template = match &qpost {
                Some(p) => resolver(ctx).page_template_slug(ctx, p),
                None => String::new(),
            };
            let mut pagename = c::get_query_var_str(ctx, "pagename");
            if (pagename.is_empty() || pagename == "0")
                && id != 0
                && let Some(p) = &qpost
            {
                pagename = p.post_name.clone();
            }
            let mut t = Vec::new();
            if !template.is_empty() && validate_file_ok(&template) {
                t.push(template);
            }
            if !pagename.is_empty() && pagename != "0" {
                let dec = rf_core::util::urldecode(&pagename);
                if dec != pagename && validate_file_ok(&dec) {
                    t.push(format!("page-{dec}.php"));
                }
                t.push(format!("page-{pagename}.php"));
            }
            if id != 0 {
                t.push(format!("page-{id}.php"));
            }
            t.push(s("page.php"));
            t
        }
        "single" => {
            let mut t = Vec::new();
            if let Some(QueriedObject::Post(p)) = &qo
                && !p.post_type.is_empty()
            {
                let template = resolver(ctx).page_template_slug(ctx, p);
                if !template.is_empty() && validate_file_ok(&template) {
                    t.push(template);
                }
                let dec = rf_core::util::urldecode(&p.post_name);
                if dec != p.post_name {
                    t.push(format!("single-{}-{dec}.php", p.post_type));
                }
                t.push(format!("single-{}-{}.php", p.post_type, p.post_name));
                t.push(format!("single-{}.php", p.post_type));
            }
            t.push(s("single.php"));
            t
        }
        "embed" => {
            let mut t = Vec::new();
            if let Some(QueriedObject::Post(p)) = &qo
                && !p.post_type.is_empty()
            {
                if let Ok(Some(fmt)) = rf_models::posts::formats::get_post_format(ctx, p.id) {
                    t.push(format!("embed-{}-{fmt}.php", p.post_type));
                }
                t.push(format!("embed-{}.php", p.post_type));
            }
            t.push(s("embed.php"));
            t
        }
        "attachment" => {
            let mut t = Vec::new();
            if let Some(QueriedObject::Post(a)) = &qo {
                let (ty, sub) = match a.post_mime_type.split_once('/') {
                    Some((x, y)) => (x.to_string(), y.split('/').next().unwrap_or("").to_string()),
                    None => (a.post_mime_type.clone(), String::new()),
                };
                if !sub.is_empty() && sub != "0" {
                    t.push(format!("{ty}-{sub}.php"));
                    t.push(format!("{sub}.php"));
                }
                t.push(format!("{ty}.php"));
            }
            t.push(s("attachment.php"));
            t
        }
        other => vec![format!("{other}.php")],
    }
}

fn typed(ctx: &Ctx, type_: &str) -> String {
    let t = template_hierarchy(ctx, type_);
    get_query_template(ctx, type_, &t)
}

pub fn get_index_template(ctx: &Ctx) -> String {
    get_query_template(ctx, "index", &[])
}
pub fn get_404_template(ctx: &Ctx) -> String {
    get_query_template(ctx, "404", &[])
}
pub fn get_archive_template(ctx: &Ctx) -> String {
    typed(ctx, "archive")
}
/// `get_post_type_archive_template()`.
pub fn get_post_type_archive_template(ctx: &Ctx) -> String {
    let pt = c::get_query_var(ctx, "post_type", json!(""));
    let pt = if crate::util::is_array(&pt) {
        arr(&pt).into_iter().next().unwrap_or(Value::Null)
    } else {
        pt
    };
    match rf_models::post_types::get_post_type_object(ctx, &vs(&pt)) {
        Some(o) if rf_core::php::truthy(&o.has_archive) => get_archive_template(ctx),
        _ => String::new(),
    }
}
pub fn get_author_template(ctx: &Ctx) -> String {
    typed(ctx, "author")
}
pub fn get_category_template(ctx: &Ctx) -> String {
    typed(ctx, "category")
}
pub fn get_tag_template(ctx: &Ctx) -> String {
    typed(ctx, "tag")
}
pub fn get_taxonomy_template(ctx: &Ctx) -> String {
    typed(ctx, "taxonomy")
}
pub fn get_date_template(ctx: &Ctx) -> String {
    get_query_template(ctx, "date", &[])
}
pub fn get_home_template(ctx: &Ctx) -> String {
    typed(ctx, "home")
}
pub fn get_front_page_template(ctx: &Ctx) -> String {
    typed(ctx, "frontpage")
}
pub fn get_privacy_policy_template(ctx: &Ctx) -> String {
    typed(ctx, "privacypolicy")
}
pub fn get_page_template(ctx: &Ctx) -> String {
    typed(ctx, "page")
}
pub fn get_search_template(ctx: &Ctx) -> String {
    get_query_template(ctx, "search", &[])
}
pub fn get_single_template(ctx: &Ctx) -> String {
    typed(ctx, "single")
}
pub fn get_embed_template(ctx: &Ctx) -> String {
    typed(ctx, "embed")
}
pub fn get_singular_template(ctx: &Ctx) -> String {
    get_query_template(ctx, "singular", &[])
}
pub fn get_attachment_template(ctx: &Ctx) -> String {
    typed(ctx, "attachment")
}

/// A conditional of the template loader.
pub type Cond = fn(&Ctx) -> bool;
/// A template getter of the template loader.
pub type Getter = fn(&Ctx) -> String;

/// The ordered `$tag_templates` list of template-loader.php.
pub fn template_loader_candidates() -> Vec<(&'static str, Cond, Getter)> {
    vec![
        ("is_embed", |ctx| c::is_embed(ctx), get_embed_template),
        ("is_404", |ctx| c::is_404(ctx), get_404_template),
        ("is_search", |ctx| c::is_search(ctx), get_search_template),
        (
            "is_front_page",
            |ctx| c::is_front_page(ctx),
            get_front_page_template,
        ),
        ("is_home", |ctx| c::is_home(ctx), get_home_template),
        (
            "is_privacy_policy",
            |ctx| c::is_privacy_policy(ctx),
            get_privacy_policy_template,
        ),
        (
            "is_post_type_archive",
            |ctx| c::is_post_type_archive(ctx, c::NO_ARG),
            get_post_type_archive_template,
        ),
        (
            "is_tax",
            |ctx| c::is_tax(ctx, c::NO_ARG, c::NO_ARG),
            get_taxonomy_template,
        ),
        (
            "is_attachment",
            |ctx| c::is_attachment(ctx, c::NO_ARG),
            get_attachment_template,
        ),
        (
            "is_single",
            |ctx| c::is_single(ctx, c::NO_ARG),
            get_single_template,
        ),
        (
            "is_page",
            |ctx| c::is_page(ctx, c::NO_ARG),
            get_page_template,
        ),
        (
            "is_singular",
            |ctx| c::is_singular(ctx, c::NO_ARG),
            get_singular_template,
        ),
        (
            "is_category",
            |ctx| c::is_category(ctx, c::NO_ARG),
            get_category_template,
        ),
        ("is_tag", |ctx| c::is_tag(ctx, c::NO_ARG), get_tag_template),
        (
            "is_author",
            |ctx| c::is_author(ctx, c::NO_ARG),
            get_author_template,
        ),
        ("is_date", |ctx| c::is_date(ctx), get_date_template),
        ("is_archive", |ctx| c::is_archive(ctx), get_archive_template),
    ]
}

/// What the template loader decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateChoice {
    /// `do_action( 'do_robots' )` was run.
    Robots,
    /// `do_action( 'do_favicon' )` was run.
    Favicon,
    /// The integrator must run `do_feed()`.
    Feed,
    /// The integrator must run wp-trackback.php.
    Trackback,
    /// The template file after `template_include` (`""` = none found; the integrator
    /// then shows the theme error for `switch_themes` users, like WordPress).
    Template(String),
}

/// The selection logic of wp-includes/template-loader.php (after `template_redirect`
/// and the HEAD check, which the front controller handles): runs the conditionals in
/// order, the matching `get_*_template()`, the `get_index_template()` fallback and the
/// `template_include` filter. Including the file is up to the caller.
pub fn template_loader(ctx: &Ctx) -> TemplateChoice {
    if c::is_robots(ctx) {
        do_action(ctx, "do_robots", &[]);
        return TemplateChoice::Robots;
    } else if c::is_favicon(ctx) {
        do_action(ctx, "do_favicon", &[]);
        return TemplateChoice::Favicon;
    } else if c::is_feed(ctx, c::NO_ARG) {
        return TemplateChoice::Feed;
    } else if c::is_trackback(ctx) {
        return TemplateChoice::Trackback;
    }
    let mut template = String::new();
    for (tag, cond, getter) in template_loader_candidates() {
        if cond(ctx) {
            template = getter(ctx);
        }
        if !template.is_empty() {
            if tag == "is_attachment" {
                remove_filter(ctx, "the_content", "prepend_attachment", None);
            }
            break;
        }
    }
    if template.is_empty() {
        template = get_index_template(ctx);
    }
    TemplateChoice::Template(vs(&apply_filters(
        ctx,
        "template_include",
        json!(template),
        &[],
    )))
}

/// `locate_template( $template_names )` through the installed [`TemplateResolver`]:
/// the first existing template file, or `""`.
pub fn locate_template(ctx: &Ctx, template_names: &[String]) -> String {
    let names: Vec<String> = template_names
        .iter()
        .filter(|n| !n.is_empty())
        .cloned()
        .collect();
    resolver(ctx).locate_template(ctx, &names)
}

/// `load_template( $_template_file, $load_once, $args )`: fires
/// `wp_before_load_template`, runs `include` (the Rust renderer of the template, which
/// echoes into `ctx`) and fires `wp_after_load_template`. The `extract( query_vars )` part
/// has no Rust equivalent: renderers read query vars with `get_query_var()`.
pub fn load_template(
    ctx: &Ctx,
    template_file: &str,
    load_once: bool,
    args: &Value,
    include: impl FnOnce(&Ctx),
) {
    let hook_args = [json!(template_file), json!(load_once), args.clone()];
    do_action(ctx, "wp_before_load_template", &hook_args);
    include(ctx);
    do_action(ctx, "wp_after_load_template", &hook_args);
}

/// `wp_should_output_buffer_template_for_enhancement()`.
pub fn wp_should_output_buffer_template_for_enhancement(ctx: &Ctx) -> bool {
    let default = rf_core::hooks::has_filter(ctx, "wp_template_enhancement_output_buffer")
        || rf_core::hooks::has_filter(ctx, "wp_finalized_template_enhancement_output_buffer");
    rf_core::php::truthy(&apply_filters(
        ctx,
        "wp_should_output_buffer_template_for_enhancement",
        json!(default),
        &[],
    ))
}

/// `wp_start_template_enhancement_output_buffer()`: opens an output buffer whose callback
/// is [`wp_finalize_template_enhancement_output_buffer`] (hooked to
/// `wp_before_include_template` at priority 1000 by [`crate::register`]).
pub fn wp_start_template_enhancement_output_buffer(ctx: &Ctx) -> bool {
    if !wp_should_output_buffer_template_for_enhancement(ctx) {
        return false;
    }
    ctx.ob_start_with(|ctx, output| {
        wp_finalize_template_enhancement_output_buffer(ctx, &output, false)
    });
    do_action(ctx, "wp_template_enhancement_output_buffer_started", &[]);
    true
}

/// `wp_finalize_template_enhancement_output_buffer( $output, $phase )`. `cleaning` = the
/// `PHP_OUTPUT_HANDLER_CLEAN` phase bit (buffer discarded: returned untouched).
/// The response is HTML when its first `Content-Type` header is `text/html` or
/// `application/xhtml+xml`, or when there is none (PHP's `default_mimetype`).
pub fn wp_finalize_template_enhancement_output_buffer(
    ctx: &Ctx,
    output: &str,
    cleaning: bool,
) -> String {
    if cleaning {
        return output.to_string();
    }
    let content_type = ctx
        .out
        .borrow()
        .headers
        .iter()
        .find(|(n, _)| n.trim().eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.to_ascii_lowercase());
    let is_html = match content_type {
        Some(v) => {
            let media = v.split(';').next().unwrap_or("").trim_matches([' ', '\t']);
            media == "text/html" || media == "application/xhtml+xml"
        }
        None => true,
    };
    if !is_html {
        do_action(
            ctx,
            "wp_finalized_template_enhancement_output_buffer",
            &[json!(output)],
        );
        return output.to_string();
    }
    let filtered = rf_core::php::to_php_string(&apply_filters(
        ctx,
        "wp_template_enhancement_output_buffer",
        json!(output),
        &[json!(output)],
    ));
    do_action(
        ctx,
        "wp_finalized_template_enhancement_output_buffer",
        &[json!(filtered)],
    );
    filtered
}

/// The include step of template-loader.php for a chosen template: fires
/// `wp_before_include_template` (which starts the template-enhancement output buffer)
/// and runs `render`, the Rust renderer for `template`, echoing into `ctx`.
pub fn include_template(ctx: &Ctx, template: &str, render: impl FnOnce(&Ctx)) {
    do_action(ctx, "wp_before_include_template", &[json!(template)]);
    render(ctx);
}
