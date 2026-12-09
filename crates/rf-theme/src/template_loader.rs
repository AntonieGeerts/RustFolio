//! Block template loading and rendering (block-template.php, theme-templates.php,
//! template-canvas.php): `locate_block_template()`, `resolve_block_template()`,
//! `get_the_block_template_html()`, the skip link, title/viewport tags and the template
//! canvas.

use crate::block_templates::{WpBlockTemplate, get_block_templates, TemplateQuery};
use crate::supports::current_theme_supports;
use rf_core::hooks::{add_action, has_filter_id, remove_filter};
use rf_core::{Ctx, Value, json};

/// `$_wp_current_template_id` / `$_wp_current_template_content` (per request).
#[derive(Debug, Clone, Default)]
pub struct CurrentTemplate {
    pub id: Option<String>,
    pub content: Option<String>,
}

/// The current template globals.
pub fn current_template(ctx: &Ctx) -> CurrentTemplate {
    ctx.st::<CurrentTemplate>().borrow().clone()
}

/// Sets `$_wp_current_template_id` / `$_wp_current_template_content`.
pub fn set_current_template(ctx: &Ctx, id: Option<String>, content: Option<String>) {
    let st = ctx.st::<CurrentTemplate>();
    let mut st = st.borrow_mut();
    st.id = id;
    st.content = content;
}

/// `_add_template_loader_filters()` (on `wp_loaded`). `_resolve_template_for_new_post()`
/// needs the main query (rf-query); this records the request flag only.
pub fn _add_template_loader_filters(ctx: &Ctx) -> bool {
    ctx.req.get.get("_wp-find-template").is_some() && current_theme_supports(ctx, "block-templates", &[])
}

/// `_resolve_template_for_new_post( $wp_query )` (on `pre_get_posts` for the main query of
/// `_wp-find-template` requests): given the main query's `page_id` / `p` query vars, returns
/// `Some("auto-draft")` when the main query must be `set( 'post_status', 'auto-draft' )`
/// (the post is an auto-draft the current user can edit). The integrator (rf-query) calls
/// this when [`_add_template_loader_filters`] returned true, once, for the main query.
pub fn _resolve_template_for_new_post(ctx: &Ctx, page_id: Option<&Value>, p: Option<&Value>) -> Option<&'static str> {
    // $post_id = $page_id ? $page_id : $p;
    let post_id = match page_id {
        Some(v) if rf_core::php::truthy(v) => Some(v),
        _ => p,
    };
    let id = post_id.map(rf_core::php::value_intval).unwrap_or(0);
    if id <= 0 {
        return None;
    }
    let post = rf_models::posts::get_post(ctx, id as u64).ok().flatten()?;
    if post.post_status == "auto-draft" && rf_models::capabilities::current_user_can(ctx, "edit_post", &[json!(post.id)]) {
        return Some("auto-draft");
    }
    None
}

/// `wp_render_empty_block_template_warning( $block_template )`.
pub fn wp_render_empty_block_template_warning(ctx: &Ctx, block_template: &WpBlockTemplate) -> String {
    rf_assets::styles::wp_enqueue_style(ctx, "wp-empty-template-alert", "", &[], Value::Bool(false), "all");
    crate::sprintf::sprintf(
        "<div id=\"wp-empty-template-alert\">\n\t\t\t<h2>%1$s</h2>\n\t\t\t<p>%2$s</p>\n\t\t\t<a href=\"%3$s\" class=\"wp-element-button\">\n\t\t\t\t%4$s\n\t\t\t</a>\n\t\t</div>",
        &[
            &rf_formatting::esc_html(ctx, &block_template.title),
            &rf_l10n::__(ctx, "This page is blank because the template is empty. You can reset or customize it in the Site Editor.", "default"),
            &crate::slots::get_edit_post_link(ctx, block_template.wp_id.unwrap_or(0), "site-editor"),
            &rf_l10n::__(ctx, "Edit template", "default"),
        ],
    )
}

/// What `locate_block_template()` decided.
#[derive(Debug, Clone, PartialEq)]
pub enum LocatedTemplate {
    /// Use this PHP template path (possibly empty: keep looking).
    Php(String),
    /// Render the block template canvas ([`template_canvas`]).
    Canvas,
    /// `_wp-find-template` requests: the JSON response body (`wp_send_json_*`).
    FindTemplateJson(Value),
}

/// `locate_block_template( $template, $type, $templates )`: `template` is the located PHP
/// template path (empty when none), `templates` the candidate file names or slugs
/// (`index.php`, `single-post.php`, `single` ...).
pub fn locate_block_template(ctx: &Ctx, template: &str, ty: &str, templates: &[String]) -> LocatedTemplate {
    if !current_theme_supports(ctx, "block-templates", &[]) {
        return LocatedTemplate::Php(template.to_string());
    }
    let mut templates: Vec<String> = templates.to_vec();
    if !template.is_empty() {
        // locate_template() has found a PHP template at the path specified by $template.
        // That means that we have a fallback candidate if we cannot find a block template
        // with higher specificity.
        let relative = template
            .replace(&format!("{}/", crate::dirs::get_stylesheet_directory(ctx)), "")
            .replace(&format!("{}/", crate::dirs::get_template_directory(ctx)), "");
        // array_search() returns false (0 as an int) when not found.
        let index = templates.iter().position(|t| *t == relative).unwrap_or(0);
        templates.truncate(index + 1);
    }
    let find_template = ctx.req.get.get("_wp-find-template").is_some();
    let block_template = resolve_block_template(ctx, ty, &templates, template);
    if let Some(bt) = block_template {
        let content = if bt.content.is_empty() || bt.content == "0" {
            if ctx.is_user_logged_in() {
                Some(wp_render_empty_block_template_warning(ctx, &bt))
            } else if bt.has_theme_file == Some(true) {
                // Show contents from theme template if user is not logged in.
                let file = crate::block_templates::_get_block_template_file(ctx, "wp_template", bt.slug.as_deref().unwrap_or(""));
                file.and_then(|f| std::fs::read(&f.path).ok()).map(|b| String::from_utf8_lossy(&b).into_owned())
            } else {
                Some(bt.content.clone())
            }
        } else {
            Some(bt.content.clone())
        };
        set_current_template(ctx, bt.id.clone(), content);
        if find_template {
            return LocatedTemplate::FindTemplateJson(json!({"success": true, "data": bt.to_value()}));
        }
    } else {
        if !template.is_empty() {
            return LocatedTemplate::Php(template.to_string());
        }
        if ty == "index" {
            if find_template {
                return LocatedTemplate::FindTemplateJson(json!({"success": false, "data": {"message": rf_l10n::__(ctx, "No matching template found.", "default")}}));
            }
        } else {
            return LocatedTemplate::Php(String::new()); // So that the template loader keeps looking for templates.
        }
    }
    // Add hooks for template canvas.
    // Add viewport meta tag.
    add_action(ctx, "wp_head", "_block_template_viewport_meta_tag", 0, |ctx, _| _block_template_viewport_meta_tag(ctx));
    // Render title tag with content, regardless of whether theme has title-tag support.
    remove_filter(ctx, "wp_head", "_wp_render_title_tag", Some(1)); // Remove conditional title tag rendering...
    add_action(ctx, "wp_head", "_block_template_render_title_tag", 1, |ctx, _| _block_template_render_title_tag(ctx)); // ...and make it unconditional.
    LocatedTemplate::Canvas
}

/// `_strip_template_file_suffix( $template_file )`.
pub fn _strip_template_file_suffix(template_file: &str) -> String {
    for suffix in [".php", ".html"] {
        if let Some(s) = template_file.strip_suffix(suffix) {
            return s.to_string();
        }
    }
    template_file.to_string()
}

/// `resolve_block_template( $template_type, $template_hierarchy, $fallback_template )`.
pub fn resolve_block_template(ctx: &Ctx, template_type: &str, template_hierarchy: &[String], fallback_template: &str) -> Option<WpBlockTemplate> {
    if template_type.is_empty() {
        return None;
    }
    let hierarchy: Vec<String> = if template_hierarchy.is_empty() { vec![template_type.to_string()] } else { template_hierarchy.to_vec() };
    let slugs: Vec<String> = hierarchy.iter().map(|t| _strip_template_file_suffix(t)).collect();
    // Find all potential templates 'wp_template' post matching the hierarchy.
    let query = TemplateQuery { slug__in: slugs.clone(), ..Default::default() };
    let mut templates = get_block_templates(ctx, &query, "wp_template");
    // Order these templates per slug priority (array_flip: the last occurrence wins).
    let priority = |slug: &str| -> i64 { slugs.iter().rposition(|s| s == slug).map(|p| p as i64).unwrap_or(0) };
    // usort() is not stable-guaranteed in PHP < 8 but is stable since PHP 8.0.
    templates.sort_by_key(|t| priority(t.slug.as_deref().unwrap_or("")));
    let theme_base_path = format!("{}/", crate::dirs::get_stylesheet_directory(ctx));
    let parent_theme_base_path = format!("{}/", crate::dirs::get_template_directory(ctx));
    // Is the active theme a child theme, and is the PHP fallback template part of it?
    if fallback_template.starts_with(&theme_base_path) && !fallback_template.contains(&parent_theme_base_path) {
        let start = fallback_template.find(&theme_base_path).unwrap_or(0) + theme_base_path.len();
        let end = fallback_template.len().saturating_sub(4);
        let fallback_template_slug = if start <= end { &fallback_template[start..end] } else { "" };
        // Is our candidate block template's slug identical to our PHP fallback template's?
        if let Some(first) = templates.first()
            && first.slug.as_deref() == Some(fallback_template_slug)
            && first.source == "theme"
        {
            // Instead, we use _get_block_template_file() to locate the block template file.
            if let Some(file) = crate::block_templates::_get_block_template_file(ctx, "wp_template", fallback_template_slug)
                && crate::dirs::get_template(ctx) == file.theme
            {
                // The block template is part of the parent theme, so we have to give
                // precedence to the child theme's PHP template.
                templates.remove(0);
            }
        }
    }
    templates.into_iter().next()
}

/// `_block_template_render_title_tag()`.
pub fn _block_template_render_title_tag(ctx: &Ctx) {
    ctx.echo(&format!("<title>{}</title>\n", crate::slots::wp_get_document_title(ctx)));
}

/// `get_the_block_template_html()`.
pub fn get_the_block_template_html(ctx: &Ctx) -> String {
    let cur = current_template(ctx);
    let Some(template_content) = cur.content.filter(|c| !c.is_empty() && c != "0") else {
        if ctx.is_user_logged_in() {
            return format!("<h1>{}</h1>", rf_l10n::esc_html__(ctx, "No matching template found", "default"));
        }
        return String::new();
    };
    let slots = crate::slots::slots(ctx);
    let mut content = match &slots.embed_run_shortcode {
        Some(f) => f(ctx, &template_content),
        None => template_content,
    };
    if let Some(f) = &slots.embed_autoembed {
        content = f(ctx, &content);
    }
    content = rf_formatting::shortcode_unautop(ctx, &content);
    content = rf_formatting::do_shortcode(ctx, &content, false);

    // Most block themes omit the `core/post-content` block in their single templates.
    // Run the Loop when a singular block template of the active theme is rendered so
    // that blocks have the post context.
    let q = crate::slots::query_facts(ctx);
    let is_theme_template = cur.id.as_deref().is_some_and(|id| id.starts_with(&format!("{}//", crate::dirs::get_stylesheet(ctx))));
    match &slots.singular_loop {
        Some(run) if is_theme_template && q.is_singular && q.post_count == 1 && q.have_posts => {
            let mut c = content.clone();
            run(ctx, &mut || {
                c = rf_blocks::do_blocks(ctx, &c);
            });
            content = c;
        }
        _ => content = rf_blocks::do_blocks(ctx, &content),
    }
    content = rf_formatting::wptexturize(ctx, &content);
    content = rf_formatting::smilies::convert_smilies(ctx, &content);
    content = crate::slots::wp_filter_content_tags(ctx, &content, "template");
    content = content.replace("]]>", "]]&gt;");

    // Wrap block template in .wp-site-blocks to allow for specific descendant styles
    // (e.g. `.wp-site-blocks > *`).
    let template_html = format!("<div class=\"wp-site-blocks\">{content}</div>");
    // Back-compat for plugins that disable functionality by unhooking one of these actions.
    if has_filter_id(ctx, "wp_footer", "the_block_template_skip_link").is_none()
        || has_filter_id(ctx, "wp_enqueue_scripts", "wp_enqueue_block_template_skip_link").is_none()
    {
        return template_html;
    }
    _block_template_add_skip_link(ctx, &template_html)
}

/// `_block_template_add_skip_link( $template_html )`.
pub fn _block_template_add_skip_link(ctx: &Ctx, template_html: &str) -> String {
    let mut p = rf_html::TagProcessor::new(template_html);
    // Find and bookmark the first DIV.wp-site-blocks.
    let q = rf_html::TagQuery { tag_name: Some("DIV".into()), class_name: Some("wp-site-blocks".into()), ..Default::default() };
    if !p.next_tag(q) {
        return template_html.to_string();
    }
    p.set_bookmark("skip_link_insertion_point");
    // Ensure the MAIN element has an ID.
    if !p.next_tag("MAIN") {
        return template_html.to_string();
    }
    let mut target = match p.get_attribute("id") {
        Some(rf_html::AttributeValue::Str(s)) => s,
        _ => String::new(),
    };
    if target.is_empty() {
        target = "wp--skip-link--target".into();
        p.set_attribute("id", target.as_str());
    }
    // Seek back to the bookmarked insertion point.
    p.seek("skip_link_insertion_point");
    let skip_link = format!(
        "<a class=\"skip-link screen-reader-text\" id=\"wp-skip-link\" href=\"{}\">{}</a>",
        rf_formatting::esc_url(ctx, &format!("#{target}")),
        rf_l10n::esc_html__(ctx, "Skip to content", "default")
    );
    p.set_bookmark("here");
    if let Some(span) = p.get_bookmark("here") {
        p.add_lexical_update(rf_html::TextReplacement::new(span.start, 0, skip_link));
    }
    p.get_updated_html()
}

/// `_block_template_viewport_meta_tag()`.
pub fn _block_template_viewport_meta_tag(ctx: &Ctx) {
    ctx.echo("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />\n");
}

/// `_block_template_render_without_post_block_context( $context )` (filter
/// `render_block_context`).
pub fn _block_template_render_without_post_block_context(context: Value) -> Value {
    let Value::Object(mut c) = context else { return context };
    // When loading a template directly and not through a page that resolves it, the
    // top-level post ID and type context get set to that of the template. Templates are
    // just the structure of a site, and they should not be available as post context
    // because blocks like Post Content would recurse infinitely.
    if c.get("postType").is_some_and(|v| v == "wp_template") {
        c.shift_remove("postId");
        c.shift_remove("postType");
    }
    Value::Object(c)
}

/// `wp_enqueue_block_template_skip_link()` (on `wp_enqueue_scripts`).
pub fn wp_enqueue_block_template_skip_link(ctx: &Ctx) {
    // Back-compat for plugins that disable functionality by unhooking this action.
    if has_filter_id(ctx, "wp_footer", "the_block_template_skip_link").is_none() {
        return;
    }
    remove_filter(ctx, "wp_footer", "the_block_template_skip_link", None);
    // Early exit if not a block theme.
    if !current_theme_supports(ctx, "block-templates", &[]) {
        return;
    }
    // Early exit if not a block template.
    if current_template(ctx).content.is_none_or(|c| c.is_empty() || c == "0") {
        return;
    }
    rf_assets::styles::wp_enqueue_style(ctx, "wp-block-template-skip-link", "", &[], Value::Bool(false), "all");
}

/// Markup of the deprecated `the_block_template_skip_link()` before / after the translated
/// "Skip to content" text (copied from deprecated.php output, byte for byte).
const SKIP_LINK_BEFORE: &str = r#"
		<style id="skip-link-styles">
		.skip-link.screen-reader-text {
			border: 0;
			clip-path: inset(50%);
			height: 1px;
			margin: -1px;
			overflow: hidden;
			padding: 0;
			position: absolute !important;
			width: 1px;
			/* Many screen reader and browser combinations announce broken words as they would appear visually. */
			word-wrap: normal !important;
			word-break: normal !important;
		}

		.skip-link.screen-reader-text:focus {
			background-color: #eee;
			clip-path: none;
			color: #444;
			display: block;
			font-size: 1em;
			height: auto;
			left: 5px;
			line-height: normal;
			padding: 15px 23px 14px;
			text-decoration: none;
			top: 5px;
			width: auto;
			z-index: 100000;
		}
	</style>
		<script>
	( function() {
		var skipLinkTarget = document.querySelector( 'main' ),
			sibling,
			skipLinkTargetID,
			skipLink;

		// Early exit if a skip-link target can't be located.
		if ( ! skipLinkTarget ) {
			return;
		}

		/*
		 * Get the site wrapper.
		 * The skip-link will be injected in the beginning of it.
		 */
		sibling = document.querySelector( '.wp-site-blocks' );

		// Early exit if the root element was not found.
		if ( ! sibling ) {
			return;
		}

		// Get the skip-link target's ID, and generate one if it doesn't exist.
		skipLinkTargetID = skipLinkTarget.id;
		if ( ! skipLinkTargetID ) {
			skipLinkTargetID = 'wp--skip-link--target';
			skipLinkTarget.id = skipLinkTargetID;
		}

		// Create the skip link.
		skipLink = document.createElement( 'a' );
		skipLink.classList.add( 'skip-link', 'screen-reader-text' );
		skipLink.href = '#' + skipLinkTargetID;
		skipLink.innerHTML = '"#;
const SKIP_LINK_AFTER: &str = r#"';

		// Inject the skip link.
		sibling.parentElement.insertBefore( skipLink, sibling );
	}() );
	</script>
	"#;

/// `the_block_template_skip_link()` (deprecated since 6.4.0; hooked to `wp_footer` for
/// backwards compatibility and unhooked by `wp_enqueue_block_template_skip_link()`): prints
/// the skip-link styles and script when it is still hooked (e.g. a plugin removed
/// `wp_enqueue_block_template_skip_link`).
pub fn the_block_template_skip_link(ctx: &Ctx) {
    crate::util::_deprecated_function(ctx, "the_block_template_skip_link", "6.4.0", "wp_enqueue_block_template_skip_link()");
    // Early exit if not a block theme.
    if !current_theme_supports(ctx, "block-templates", &[]) {
        return;
    }
    // Early exit if not a block template.
    if current_template(ctx).content.is_none_or(|c| c.is_empty() || c == "0") {
        return;
    }
    ctx.echo(SKIP_LINK_BEFORE);
    ctx.echo(&rf_l10n::esc_html__(ctx, "Skip to content", "default"));
    ctx.echo(SKIP_LINK_AFTER);
}

/// Front-end callbacks used by [`template_canvas`] (they live in other crates).
pub struct CanvasCallbacks<'a> {
    /// `language_attributes()` markup (e.g. `lang="en-US"`).
    pub language_attributes: &'a dyn Fn(&Ctx) -> String,
    /// `bloginfo( 'charset' )`.
    pub charset: &'a dyn Fn(&Ctx) -> String,
    /// `wp_head()`: echoes the head markup.
    pub wp_head: &'a dyn Fn(&Ctx),
    /// `body_class()` markup (e.g. `class="home blog wp-embed-responsive"`).
    pub body_class: &'a dyn Fn(&Ctx) -> String,
    /// `wp_body_open()`.
    pub wp_body_open: &'a dyn Fn(&Ctx),
    /// `wp_footer()`.
    pub wp_footer: &'a dyn Fn(&Ctx),
}

/// Default canvas callbacks: `do_action( 'wp_head' )`, `do_action( 'wp_body_open' )`,
/// `do_action( 'wp_footer' )`, and the language/body-class slots.
pub fn default_canvas_callbacks<'a>() -> CanvasCallbacks<'a> {
    CanvasCallbacks {
        language_attributes: &|ctx| match crate::slots::slots(ctx).language_attributes {
            Some(f) => f(ctx),
            None => rf_core::bloginfo::get_language_attributes(ctx, "html"),
        },
        charset: &|ctx| {
            let c = if ctx.app.has_db() { rf_core::options::get_option_str(ctx, "blog_charset") } else { String::new() };
            let c = if c.is_empty() { "UTF-8".to_string() } else { c };
            rf_core::hooks::apply_filters_str(ctx, "bloginfo", c, &[json!("charset")])
        },
        wp_head: &|ctx| rf_core::hooks::do_action(ctx, "wp_head", &[]),
        body_class: &|ctx| match crate::slots::slots(ctx).body_class {
            Some(f) => f(ctx),
            None => "class=\"\"".to_string(),
        },
        wp_body_open: &|ctx| rf_core::hooks::do_action(ctx, "wp_body_open", &[]),
        wp_footer: &|ctx| rf_core::hooks::do_action(ctx, "wp_footer", &[]),
    }
}

/// template-canvas.php: renders the current block template document (echoed).
pub fn template_canvas(ctx: &Ctx, cb: &CanvasCallbacks<'_>) {
    // Get the template HTML. This needs to run before <head> so that blocks can add scripts
    // and styles in wp_head().
    let template_html = get_the_block_template_html(ctx);
    ctx.echo(&format!("<!DOCTYPE html>\n<html {}>\n<head>\n\t<meta charset=\"{}\" />\n\t", (cb.language_attributes)(ctx), (cb.charset)(ctx)));
    (cb.wp_head)(ctx);
    ctx.echo(&format!("</head>\n\n<body {}>\n", (cb.body_class)(ctx)));
    (cb.wp_body_open)(ctx);
    ctx.echo("\n");
    ctx.echo(&template_html);
    ctx.echo("\n");
    (cb.wp_footer)(ctx);
    ctx.echo("</body>\n</html>\n");
}
