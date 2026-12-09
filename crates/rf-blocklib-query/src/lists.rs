//! The widget-like blocks: `core/latest-posts`, `core/archives`, `core/calendar`,
//! `core/categories` and `core/tag-cloud` (wp-includes/blocks/*.php), plus
//! `_wp_apply_block_content_filters()` (blocks.php).

use crate::thumbnail::{get_the_post_thumbnail, update_post_thumbnail_cache};
use crate::util::{attr, bctx, esc_attr, esc_html, esc_url, kses_post, nonempty, s, t, wrapper_with_class};
use rf_blocks::Block;
use rf_core::hooks::{add_filter, apply_filters, remove_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::sprintf;
use rf_core::{Ctx, Map, Value, json};
use rf_html::TagProcessor;
use rf_query::WpQuery;

/// `_wp_apply_block_content_filters( $content, $context )` (without the `$seen_ids`
/// bookkeeping, which callers do themselves).
pub fn _wp_apply_block_content_filters(ctx: &Ctx, content: &str, context: &str) -> String {
    let mut content = rf_formatting::autop::shortcode_unautop(ctx, content);
    content = rf_formatting::shortcodes::do_shortcode(ctx, &content, false);
    content = rf_blocks::do_blocks(ctx, &content);
    content = rf_formatting::texturize::wptexturize(ctx, &content);
    content = rf_formatting::smilies::convert_smilies(ctx, &content);
    content = rf_media::img::wp_filter_content_tags(ctx, &content, Some(context));
    rf_media::embed::autoembed(ctx, &content)
}

// ---------------------------------------------------------------------------------------
// core/latest-posts
// ---------------------------------------------------------------------------------------

/// `global $block_core_latest_posts_excerpt_length` and `static $rendering_stack`.
#[derive(Default)]
struct LatestPostsState {
    excerpt_length: Value,
    rendering_stack: Vec<u64>,
}

/// Hook id of `block_core_latest_posts_get_excerpt_length`.
pub const LATEST_POSTS_EXCERPT_LENGTH_ID: &str = "block_core_latest_posts_get_excerpt_length";

/// `block_core_latest_posts_get_excerpt_length()`.
pub fn block_core_latest_posts_get_excerpt_length(ctx: &Ctx) -> Value {
    ctx.st::<LatestPostsState>().borrow().excerpt_length.clone()
}

/// `block_core_latest_posts_migrate_categories( $block )` — the `render_block_data` filter.
pub fn block_core_latest_posts_migrate_categories(mut block: Value) -> Value {
    let migrate = block.get("blockName").and_then(Value::as_str) == Some("core/latest-posts")
        && block.get("attrs").and_then(|a| a.get("categories")).is_some_and(|c| truthy(c) && c.is_string());
    if migrate {
        let id = rf_core::php::absint(&block["attrs"]["categories"]);
        if let Some(a) = block.get_mut("attrs").and_then(Value::as_object_mut) {
            a.insert("categories".into(), json!([{"id": id}]));
        }
    }
    block
}

/// `render_block_core_latest_posts( $attributes )`.
pub fn render_block_core_latest_posts(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let a = |k: &str| attr(attributes, &[k]).cloned().unwrap_or(Value::Null);
    let mut args = Map::new();
    args.insert("posts_per_page".into(), a("postsToShow"));
    args.insert("post_status".into(), json!("publish"));
    args.insert("order".into(), a("order"));
    args.insert("orderby".into(), a("orderBy"));
    args.insert("ignore_sticky_posts".into(), json!(true));
    args.insert("no_found_rows".into(), json!(true));

    ctx.st::<LatestPostsState>().borrow_mut().excerpt_length = a("excerptLength");
    add_filter(ctx, "excerpt_length", LATEST_POSTS_EXCERPT_LENGTH_ID, 20, |ctx, _, _| block_core_latest_posts_get_excerpt_length(ctx));

    if let Some(cats) = attr(attributes, &["categories"]).filter(|v| truthy(v)) {
        // array_column( $attributes['categories'], 'id' ).
        let ids: Vec<Value> = match cats {
            Value::Array(l) => l.iter().filter_map(|c| c.get("id").cloned()).collect(),
            Value::Object(o) => o.values().filter_map(|c| c.get("id").cloned()).collect(),
            _ => Vec::new(),
        };
        args.insert("category__in".into(), Value::Array(ids));
    }
    if let Some(author) = attr(attributes, &["selectedAuthor"]) {
        args.insert("author".into(), author.clone());
    }

    let query = WpQuery::new(ctx, &Value::Object(args));
    if attr(attributes, &["displayFeaturedImage"]).is_some_and(truthy) {
        update_post_thumbnail_cache(ctx, Some(&query));
    }

    let mut list_items_markup = String::new();
    // Snapshot the current global post so it can be restored after the loop.
    let previous_post = rf_query::global_post(ctx);
    while query.have_posts(ctx) {
        query.the_post(ctx);
        let Some(post) = rf_query::global_post(ctx) else { continue };
        let post_link = esc_url(ctx, &rf_query::links::get_permalink(ctx, &post));
        let mut title = rf_query::post_template::get_the_title(ctx, None);
        if !truthy(&Value::String(title.clone())) {
            title = t(ctx, "(no title)");
        }
        list_items_markup.push_str("<li>");

        if truthy(&a("displayFeaturedImage")) && rf_models::attachments::has_post_thumbnail(ctx, post.id).unwrap_or(false) {
            let mut image_style = String::new();
            if let Some(w) = attr(attributes, &["featuredImageSizeWidth"]) {
                image_style.push_str(&format!("max-width:{}px;", to_php_string(w)));
            }
            if let Some(h) = attr(attributes, &["featuredImageSizeHeight"]) {
                image_style.push_str(&format!("max-height:{}px;", to_php_string(h)));
            }
            let mut image_classes = "wp-block-latest-posts__featured-image".to_string();
            if let Some(al) = attr(attributes, &["featuredImageAlign"]) {
                image_classes.push_str(&format!(" align{}", to_php_string(al)));
            }
            let mut featured_image = get_the_post_thumbnail(ctx, None, &a("featuredImageSizeSlug"), &json!({"style": esc_attr(ctx, &image_style)}));
            if truthy(&a("addLinkToFeaturedImage")) {
                featured_image = format!("<a href=\"{}\" aria-label=\"{}\">{featured_image}</a>", esc_url(ctx, &post_link), esc_attr(ctx, &title));
            }
            list_items_markup.push_str(&format!("<div class=\"{}\">{featured_image}</div>", esc_attr(ctx, &image_classes)));
        }

        list_items_markup.push_str(&format!("<a class=\"wp-block-latest-posts__post-title\" href=\"{}\">{title}</a>", esc_url(ctx, &post_link)));

        if attr(attributes, &["displayAuthor"]).is_some_and(truthy) {
            let author_display_name = rf_query::author_template::get_the_author_meta(ctx, "display_name", 0);
            let byline = sprintf(&t(ctx, "by %s"), &[&author_display_name]);
            if !author_display_name.is_empty() && author_display_name != "0" {
                list_items_markup.push_str(&format!("<div class=\"wp-block-latest-posts__post-author\">{byline}</div>"));
            }
        }

        if attr(attributes, &["displayPostDate"]).is_some_and(truthy) {
            list_items_markup.push_str(&format!(
                "<time datetime=\"{}\" class=\"wp-block-latest-posts__post-date\">{}</time>",
                esc_attr(ctx, &rf_query::general_template::get_the_date(ctx, "c", None).unwrap_or_default()),
                rf_query::general_template::get_the_date(ctx, "", None).unwrap_or_default()
            ));
        }

        let display_content = attr(attributes, &["displayPostContent"]).is_some_and(truthy);
        let radio = attr(attributes, &["displayPostContentRadio"]).map(to_php_string);
        if display_content && radio.as_deref() == Some("excerpt") {
            let mut trimmed_excerpt = rf_query::post_template::get_the_excerpt(ctx, None);
            // Adds a "Read more" link with screen reader text. [&hellip;] is the default
            // excerpt ending from wp_trim_excerpt() in Core.
            if trimmed_excerpt.ends_with(" [&hellip;]") {
                // The global may have been changed by a nested latest-posts block.
                let excerpt_global = block_core_latest_posts_get_excerpt_length(ctx);
                let excerpt_length = value_intval(&apply_filters(ctx, "excerpt_length", excerpt_global.clone(), &[]));
                if excerpt_length <= value_intval(&excerpt_global) {
                    trimmed_excerpt.truncate(trimmed_excerpt.len() - 11);
                    trimmed_excerpt.push_str(&sprintf(
                        &t(
                            ctx,
                            "… <a class=\"wp-block-latest-posts__read-more\" href=\"%1$s\" rel=\"noopener\">Read more<span class=\"screen-reader-text\">: %2$s</span></a>",
                        ),
                        &[&esc_url(ctx, &post_link), &esc_html(ctx, &title)],
                    ));
                }
            }
            if rf_query::post_template::post_password_required(ctx, None) {
                trimmed_excerpt = t(ctx, "This content is password protected.");
            }
            list_items_markup.push_str(&format!("<div class=\"wp-block-latest-posts__post-excerpt\">{trimmed_excerpt}</div>"));
        }

        if display_content && radio.as_deref() == Some("full_post") {
            let post_content = if rf_query::post_template::post_password_required(ctx, None) {
                t(ctx, "This content is password protected.")
            } else {
                let post_id = post.id;
                let raw = rf_models::posts::get_post_field(ctx, "post_content", post_id, "raw").map(|v| to_php_string(&v)).unwrap_or_default();
                // Check if we're already rendering this post to prevent infinite recursion.
                if ctx.st::<LatestPostsState>().borrow().rendering_stack.contains(&post_id) {
                    String::new()
                } else {
                    ctx.st::<LatestPostsState>().borrow_mut().rendering_stack.push(post_id);
                    let c = _wp_apply_block_content_filters(ctx, &raw, "latest-posts");
                    ctx.st::<LatestPostsState>().borrow_mut().rendering_stack.pop();
                    c
                }
            };
            let post_content = post_content.replace("]]>", "]]&gt;");
            list_items_markup.push_str(&format!("<div class=\"wp-block-latest-posts__post-full-content\">{post_content}</div>"));
        }

        list_items_markup.push_str("</li>\n");
    }

    // Restore the post context that was active before this secondary query.
    rf_query::set_global_post(ctx, previous_post.clone());
    if let Some(p) = &previous_post {
        rf_query::conditionals::setup_postdata(ctx, p);
    }

    remove_filter(ctx, "excerpt_length", LATEST_POSTS_EXCERPT_LENGTH_ID, Some(20));

    let layout = attr(attributes, &["layout"]).cloned().unwrap_or(json!({}));
    let legacy_layout_type = if attr(attributes, &["postLayout"]).map(to_php_string).as_deref() == Some("grid") { "grid" } else { "default" };
    let layout_type = layout.get("type").filter(|v| !v.is_null()).map(to_php_string).unwrap_or_else(|| legacy_layout_type.to_string());
    let column_count = layout.get("columnCount").filter(|v| !v.is_null()).or_else(|| attr(attributes, &["columns"])).cloned();

    let mut classes = vec!["wp-block-latest-posts__list".to_string()];
    if layout_type == "grid" {
        classes.push("is-grid".into());
    }
    if layout_type == "grid" && column_count.as_ref().is_some_and(truthy) {
        let c = format!("columns-{}", s(column_count.as_ref()));
        classes.push(rf_formatting::sanitize::sanitize_title(ctx, &c, "", "save"));
    }
    if layout_type == "grid" && column_count.as_ref().is_some_and(truthy) && layout.get("minimumColumnWidth").is_some_and(truthy) {
        classes.push("has-native-responsive-grid".into());
    }
    if attr(attributes, &["displayPostDate"]).is_some_and(truthy) {
        classes.push("has-dates".into());
    }
    if attr(attributes, &["displayAuthor"]).is_some_and(truthy) {
        classes.push("has-author".into());
    }
    if crate::util::has_link_color(attributes) {
        classes.push("has-link-color".into());
    }
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    format!("<ul {wrapper_attributes}>{list_items_markup}</ul>")
}

// ---------------------------------------------------------------------------------------
// core/archives
// ---------------------------------------------------------------------------------------

/// The inline dropdown script of the Archives / Categories blocks
/// (`block_core_archives_build_dropdown_script()` / `build_dropdown_script_block_core_categories()`).
fn dropdown_script(ctx: &Ctx, template: &str, function: &str, dropdown_id: &str) -> String {
    let exports = json!([dropdown_id, rf_core::links::home_url(ctx, "")]);
    let flags = rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() };
    let json = rf_core::util::php_json_encode(&exports, flags);
    let body = template.replace("{EXPORTS}", &json);
    let data = format!("{body}\n//# sourceURL={}", rf_core::util::rawurlencode(function));
    rf_assets::tags::wp_get_inline_script_tag(ctx, &data, Map::new())
}

/// `block_core_archives_build_dropdown_script( $dropdown_id )`.
pub fn block_core_archives_build_dropdown_script(ctx: &Ctx, dropdown_id: &str) -> String {
    dropdown_script(ctx, include_str!("js/archives_dropdown.js"), "block_core_archives_build_dropdown_script", dropdown_id)
}

/// `build_dropdown_script_block_core_categories( $dropdown_id )`.
pub fn build_dropdown_script_block_core_categories(ctx: &Ctx, dropdown_id: &str) -> String {
    dropdown_script(ctx, include_str!("js/categories_dropdown.js"), "build_dropdown_script_block_core_categories", dropdown_id)
}

/// `render_block_core_archives( $attributes )`.
pub fn render_block_core_archives(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let show_post_count = nonempty(attr(attributes, &["showPostCounts"]));
    let type_ = attr(attributes, &["type"]).cloned().unwrap_or(json!("monthly"));

    if nonempty(attr(attributes, &["displayAsDropdown"])) {
        let class = "wp-block-archives-dropdown";
        let dropdown_id = rf_core::util::wp_unique_id(ctx, "wp-block-archives-");
        let title = t(ctx, "Archives");
        let mut dropdown_args =
            apply_filters(ctx, "widget_archives_dropdown_args", json!({"type": type_, "format": "option", "show_post_count": show_post_count}), &[]);
        if let Some(m) = dropdown_args.as_object_mut() {
            m.insert("echo".into(), json!(0));
        }
        let archives = rf_query::general_template::wp_get_archives(ctx, &dropdown_args).unwrap_or_default();
        let wrapper_attributes = wrapper_with_class(ctx, class);
        let label = match dropdown_args.get("type").map(to_php_string).as_deref() {
            Some("yearly") => t(ctx, "Select Year"),
            Some("monthly") => t(ctx, "Select Month"),
            Some("daily") => t(ctx, "Select Day"),
            Some("weekly") => t(ctx, "Select Week"),
            _ => t(ctx, "Select Post"),
        };
        let show_label = if nonempty(attr(attributes, &["showLabel"])) { "" } else { " screen-reader-text" };
        let mut block_content = format!(
            "<label for=\"{dropdown_id}\" class=\"wp-block-archives__label{show_label}\">{}</label>\n\t\t<select id=\"{}\" name=\"archive-dropdown\">\n\t\t<option value=\"\">{}</option>{archives}</select>",
            esc_html(ctx, &title),
            esc_attr(ctx, &dropdown_id),
            esc_html(ctx, &label)
        );
        // Inject the dropdown script immediately after the select dropdown.
        block_content.push_str(&block_core_archives_build_dropdown_script(ctx, &dropdown_id));
        return format!("<div {wrapper_attributes}>{block_content}</div>");
    }

    let class = "wp-block-archives-list";
    let mut archives_args = apply_filters(ctx, "widget_archives_args", json!({"type": type_, "show_post_count": show_post_count}), &[]);
    if let Some(m) = archives_args.as_object_mut() {
        m.insert("echo".into(), json!(0));
    }
    let archives = rf_query::general_template::wp_get_archives(ctx, &archives_args).unwrap_or_default();
    let wrapper_attributes = wrapper_with_class(ctx, class);
    if archives.is_empty() || archives == "0" {
        return format!("<div {wrapper_attributes}>{}</div>", t(ctx, "No archives to show."));
    }
    format!("<ul {wrapper_attributes}>{archives}</ul>")
}

// ---------------------------------------------------------------------------------------
// core/calendar
// ---------------------------------------------------------------------------------------

/// `block_core_calendar_update_has_published_posts()`.
pub fn block_core_calendar_update_has_published_posts(ctx: &Ctx) -> bool {
    let sql = format!("SELECT 1 as test FROM {} WHERE post_type = 'post' AND post_status = 'publish' LIMIT 1", ctx.db().posts());
    let has = ctx.db().get_var(&sql, ()).ok().flatten().is_some_and(|v| truthy(&Value::String(v)));
    if let Err(e) = rf_core::options::update_option(ctx, "wp_calendar_block_has_published_posts", json!(has), None) {
        tracing::warn!("update_option(wp_calendar_block_has_published_posts) failed: {e}");
    }
    has
}

/// `block_core_calendar_has_published_posts()`.
pub fn block_core_calendar_has_published_posts(ctx: &Ctx) -> bool {
    let v = rf_core::options::get_option_or(ctx, "wp_calendar_block_has_published_posts", Value::Null);
    if !v.is_null() {
        return truthy(&v);
    }
    block_core_calendar_update_has_published_posts(ctx)
}

/// `block_core_calendar_update_has_published_post_on_delete( $post_id )`.
pub fn block_core_calendar_update_has_published_post_on_delete(ctx: &Ctx, post_id: u64) {
    let Some(post) = crate::util::get_post(ctx, post_id) else { return };
    if post.post_status != "publish" || post.post_type != "post" {
        return;
    }
    block_core_calendar_update_has_published_posts(ctx);
}

/// `block_core_calendar_update_has_published_post_on_transition_post_status( $new_status,
/// $old_status, $post )`.
pub fn block_core_calendar_update_has_published_post_on_transition_post_status(ctx: &Ctx, new_status: &str, old_status: &str, post: &Value) {
    if new_status == old_status {
        return;
    }
    let post_type = post.get("post_type").map(to_php_string).unwrap_or_default();
    if post_type != "post" {
        return;
    }
    if new_status != "publish" && old_status != "publish" {
        return;
    }
    block_core_calendar_update_has_published_posts(ctx);
}

/// `render_block_core_calendar( $attributes )`.
pub fn render_block_core_calendar(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    // Calendar shouldn't be rendered when there are no published posts on the site.
    if !block_core_calendar_has_published_posts(ctx) {
        if ctx.is_user_logged_in() {
            return format!("<div>{}</div>", t(ctx, "The calendar block is hidden because there are no published posts."));
        }
        return String::new();
    }
    let previous_monthnum = rf_query::registered_global(ctx, "monthnum");
    let previous_year = rf_query::registered_global(ctx, "year");
    let mut overridden = false;
    if let (Some(month), Some(year)) = (attr(attributes, &["month"]), attr(attributes, &["year"])) {
        let permalink_structure = rf_core::options::get_option_str(ctx, "permalink_structure");
        if permalink_structure.contains("%monthnum%") && permalink_structure.contains("%year%") {
            let (month, year) = (month.clone(), year.clone());
            rf_query::with_globals_mut(ctx, |g| {
                g.registered.insert("monthnum".into(), month);
                g.registered.insert("year".into(), year);
            });
            overridden = true;
        }
    }

    // Text color.
    let am = crate::util::amap(attributes);
    let preset_text_color = am.get("textColor").map(|c| format!("var:preset|color|{}", to_php_string(c)));
    let custom_text_color = attr(attributes, &["style", "color", "text"]).cloned();
    let text = match preset_text_color.filter(|p| !p.is_empty()) {
        Some(p) => json!(p),
        None => custom_text_color.unwrap_or(Value::Null),
    };
    // Background Color.
    let preset_background_color = am.get("backgroundColor").map(|c| format!("var:preset|color|{}", to_php_string(c)));
    let custom_background_color = attr(attributes, &["style", "color", "background"]).cloned();
    let background = match preset_background_color.filter(|p| !p.is_empty()) {
        Some(p) => json!(p),
        None => custom_background_color.unwrap_or(Value::Null),
    };
    // Generate color styles and classes.
    let styles = rf_themejson::style_engine::wp_style_engine_get_styles(
        ctx,
        &json!({"color": {"text": text, "background": background}}),
        &rf_themejson::style_engine::StyleEngineOptions { convert_vars_to_classnames: true, ..Default::default() },
    );
    let css = styles.css.clone().unwrap_or_default();
    let inline_styles = if css.is_empty() || css == "0" { String::new() } else { format!(" style=\"{}\"", esc_attr(ctx, &css)) };
    let cls = styles.classnames.clone().unwrap_or_default();
    let mut classnames = if cls.is_empty() || cls == "0" { String::new() } else { format!(" {}", esc_attr(ctx, &cls)) };
    if crate::util::has_link_color(attributes) {
        classnames.push_str(" has-link-color");
    }

    // Apply color classes and styles to the calendar.
    let calendar = rf_query::general_template::get_calendar(ctx, &json!({"initial": true, "display": false})).unwrap_or_default();
    let calendar = calendar.replace("<table", &format!("<table{inline_styles}"));
    let calendar = calendar.replace("class=\"wp-calendar-table", &format!("class=\"wp-calendar-table{classnames}"));

    let wrapper_attributes = crate::util::wrapper(ctx);
    let output = format!("<div {wrapper_attributes}>{calendar}</div>");

    if overridden {
        rf_query::with_globals_mut(ctx, |g| {
            g.registered.insert("monthnum".into(), previous_monthnum);
            g.registered.insert("year".into(), previous_year);
        });
    }
    output
}

// ---------------------------------------------------------------------------------------
// core/categories
// ---------------------------------------------------------------------------------------

/// `static $block_id` of `render_block_core_categories()`.
#[derive(Default)]
struct CategoriesBlockId(u64);

/// `render_block_core_categories( $attributes, $content, $block )`.
pub fn render_block_core_categories(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let block_id = {
        let st = ctx.st::<CategoriesBlockId>();
        let mut st = st.borrow_mut();
        st.0 += 1;
        st.0
    };
    let taxonomy_name = s(attr(attributes, &["taxonomy"]));
    let taxonomy = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy_name);
    let mut args = Map::new();
    args.insert("echo".into(), json!(false));
    args.insert("hierarchical".into(), json!(nonempty(attr(attributes, &["showHierarchy"]))));
    args.insert("orderby".into(), json!("name"));
    args.insert("show_count".into(), json!(nonempty(attr(attributes, &["showPostCounts"]))));
    args.insert("taxonomy".into(), json!(taxonomy_name));
    args.insert("title_li".into(), json!(""));
    args.insert("hide_empty".into(), json!(!nonempty(attr(attributes, &["showEmpty"]))));
    if nonempty(attr(attributes, &["showOnlyTopLevel"])) {
        args.insert("parent".into(), json!(0));
    }

    let (wrapper_markup_type, items_markup, label_text, label_class, id) = if nonempty(attr(attributes, &["displayAsDropdown"])) {
        let id = format!("wp-block-categories-{block_id}");
        let query_var = taxonomy.as_ref().map(|t| t.query_var.clone()).unwrap_or(Value::Null);
        let singular = taxonomy.as_ref().and_then(|t| t.labels.get("singular_name").cloned()).unwrap_or_default();
        args.insert("id".into(), json!(id));
        args.insert("name".into(), query_var.clone());
        args.insert("value_field".into(), json!("slug"));
        args.insert("show_option_none".into(), json!(sprintf(&t(ctx, "Select %s"), &[&singular])));
        // Pre-select the current term using query var.
        args.insert("selected".into(), rf_query::conditionals::get_query_var(ctx, &to_php_string(&query_var), json!("")));
        let show_label = if nonempty(attr(attributes, &["showLabel"])) { "" } else { " screen-reader-text" };
        let default_label = taxonomy.as_ref().map(|t| t.label.clone()).unwrap_or_default();
        let label_text = match attr(attributes, &["label"]).filter(|v| truthy(v)) {
            Some(l) => kses_post(ctx, &to_php_string(l)),
            None => default_label,
        };
        let mut items_markup = rf_query::category_template::wp_dropdown_categories(ctx, &Value::Object(args));
        if !ctx.is_admin() {
            // Inject the dropdown script immediately after the select dropdown.
            if let Some(pos) = items_markup.find("</select>") {
                let at = pos + "</select>".len();
                items_markup.insert_str(at, &build_dropdown_script_block_core_categories(ctx, &id));
            }
        }
        ("dropdown", items_markup, label_text, show_label.to_string(), id)
    } else {
        let no_terms = taxonomy.as_ref().and_then(|t| t.labels.get("no_terms").cloned()).unwrap_or_default();
        args.insert("show_option_none".into(), json!(no_terms));
        let mut items_markup = rf_query::category_template::wp_list_categories(ctx, &Value::Object(args)).unwrap_or_default();
        if bctx(block, &["enhancedPagination"]).is_some_and(truthy) {
            let mut p = TagProcessor::new(items_markup.clone());
            while p.next_tag("a") {
                p.set_attribute("data-wp-on--click", "core/query::actions.navigate");
            }
            items_markup = p.get_updated_html();
        }
        ("list", items_markup, String::new(), String::new(), String::new())
    };

    let wrapper_attributes = wrapper_with_class(ctx, &format!("wp-block-categories-{wrapper_markup_type} wp-block-categories-taxonomy-{taxonomy_name}"));
    if wrapper_markup_type == "dropdown" {
        format!(
            "<div {wrapper_attributes}><label class=\"wp-block-categories__label{label_class}\" for=\"{}\">{label_text}</label>{items_markup}</div>",
            esc_attr(ctx, &id)
        )
    } else {
        format!("<ul {wrapper_attributes}>{items_markup}</ul>")
    }
}

// ---------------------------------------------------------------------------------------
// core/tag-cloud
// ---------------------------------------------------------------------------------------

/// `render_block_core_tag_cloud( $attributes )`.
pub fn render_block_core_tag_cloud(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    static UNIT_RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i-u)^[0-9.]+([a-z%]+)$").unwrap());
    let smallest_font_size = s(attr(attributes, &["smallestFontSize"]));
    // PCRE `$` also matches before a final newline.
    let unit_subject = smallest_font_size.strip_suffix('\n').unwrap_or(&smallest_font_size);
    let unit = UNIT_RE.captures(unit_subject).map(|c| c[1].to_string()).unwrap_or_else(|| "pt".into());
    let a = |k: &str| attr(attributes, &[k]).cloned().unwrap_or(Value::Null);
    let float = |k: &str| json!(rf_core::php::floatval(&s(attr(attributes, &[k]))));
    let args = json!({
        "echo": false,
        "unit": unit,
        "taxonomy": a("taxonomy"),
        "show_count": a("showTagCounts"),
        "number": a("numberOfTags"),
        "smallest": float("smallestFontSize"),
        "largest": float("largestFontSize"),
    });
    let tag_cloud = rf_query::category_template::wp_tag_cloud(ctx, &args).unwrap_or(Value::Null);
    let tag_cloud = if !truthy(&tag_cloud) {
        // Display placeholder content when there are no tags only in editor.
        if rf_auth::request::wp_is_serving_rest_request(ctx) {
            t(ctx, "There&#8217;s no content to show here yet.")
        } else {
            return String::new();
        }
    } else {
        to_php_string(&tag_cloud)
    };
    let wrapper_attributes = crate::util::wrapper(ctx);
    format!("<p {wrapper_attributes}>{tag_cloud}</p>")
}
