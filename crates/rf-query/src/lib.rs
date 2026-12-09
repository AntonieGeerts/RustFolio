//! # rf-query — the WordPress query layer and the query-dependent template tags
//!
//! A 1:1 port of `class-wp-query.php`, `class-wp-tax-query.php`, `query.php`,
//! `template.php`, `post-template.php` (+ `Walker`, `Walker_Page`, `Walker_PageDropdown`),
//! `author-template.php`, `category-template.php` (+ `Walker_Category`,
//! `Walker_CategoryDropdown`) and the query-dependent part of `general-template.php`.
//! Output (SQL, IDs, markup) is byte-identical to WordPress 7.1.5; the test suite diffs it
//! against PHP (`tests/`).
//!
//! ## Public API (by module)
//!
//! * [`query`] — [`WpQuery`] (`WP_Query`, used as `Rc<WpQuery>`):
//!   `WpQuery::new(ctx, &args)`, `empty()`, `query(ctx, &args) -> RfResult<PostsResult>`,
//!   `parse_query`, `parse_query_vars`, `parse_tax_query`, `get_posts`, `get(var, default)`,
//!   `get_str`, `set`, `init`, `fill_query_vars`, `set_404`, `is_main_query(ctx)`,
//!   the loop (`have_posts`, `the_post`, `next_post`, `rewind_posts`, `have_comments`,
//!   `the_comment`, `next_comment`, `rewind_comments`), `get_queried_object(ctx) ->
//!   Option<QueriedObject>`, `get_queried_object_id(ctx) -> i64`, `generate_postdata`,
//!   `setup_postdata`, `reset_postdata`, every `is_*` method, accessors (`data()`,
//!   `data_mut()`, `flags() -> QueryFlags`, `posts()`, `post()`, `request()`,
//!   `found_posts()`, `max_num_pages()`, `post_count()`, `query_vars()`, `to_value()`).
//!   Free functions `get_posts(ctx, &args) -> Vec<Post>`, `update_post_caches`,
//!   `prime_post_caches`, `update_post_author_caches`, `get_default_feed`.
//!   Hooks that receive `&$this` in PHP (`pre_get_posts`, `parse_query`, `posts_where`,
//!   `the_post`, `loop_start` ...) get a snapshot (`to_value()`) as argument; Rust
//!   callbacks reach the live object with [`hooked_query`]. Changes to `query_vars` in the
//!   snapshot returned from `pre_get_posts` / `parse_query` are applied back.
//! * [`tax_query`] — `TaxQuery` (`WP_Tax_Query`): `new(&Value)`, `get_sql(ctx, table, col)`,
//!   `queries`, `queried_terms`. Meta / date queries reuse rf-models' `MetaQuery` /
//!   `DateQuery`.
//! * [`state`] (re-exported at the root) — the globals: `main_query` (`$wp_query`),
//!   `the_main_query` (`$wp_the_query`), `set_wp_query`, `set_main_query`,
//!   `global_post` / `set_global_post`, `global_authordata`, `global_id`, `global_page`,
//!   `global_paged`, `global_comment`, `registered_global`, `register_globals` (the query
//!   part of `WP::register_globals()`), `with_globals[_mut]`, `hooked_query`.
//! * [`conditionals`] — `query.php`: `get_query_var`, `set_query_var`,
//!   `get_queried_object[_id]`, `query_posts`, `wp_reset_query`, `wp_reset_postdata`, every
//!   `is_*()` conditional, `have_posts`, `the_post`, `in_the_loop`, `rewind_posts`,
//!   `have_comments`, `the_comment`, `setup_postdata`, `generate_postdata`,
//!   `wp_old_slug_redirect`, `old_slug_redirect_url`, `find_post_by_old_slug`,
//!   `find_post_by_old_date`.
//! * [`template`] — `template.php` + the `template-loader.php` decision list:
//!   `get_query_template(ctx, type, &templates)`, `template_hierarchy(ctx, type)`, every
//!   `get_*_template(ctx)`, `get_page_template_slug`, `template_loader_candidates()`,
//!   `template_loader(ctx) -> TemplateChoice` (fires `template_include`),
//!   `include_template(ctx, path, render)` (fires `wp_before_include_template`),
//!   `locate_template(ctx, &names)`, `load_template(ctx, file, load_once, &args, render)`
//!   (`wp_before_load_template` / `wp_after_load_template`), the template-enhancement
//!   output buffer (`wp_should_output_buffer_template_for_enhancement`,
//!   `wp_start_template_enhancement_output_buffer`,
//!   `wp_finalize_template_enhancement_output_buffer`).
//! * [`post_template`] — `post-template.php`: `get_the_id`, `get_the_title`, `the_title`,
//!   `the_title_attribute`, `get_the_guid`, `get_the_content`, `the_content`,
//!   `get_the_excerpt`, `the_excerpt`, `has_excerpt`, `wp_trim_excerpt`, `get_post_class`,
//!   `post_class`, `get_body_class`, `body_class`, `post_password_required`,
//!   `wp_link_pages`, `wp_link_page`, `get_post_custom`, `get_post_custom_keys`,
//!   `get_post_custom_values`, `the_meta`, `wp_list_pages`,
//!   `wp_dropdown_pages`, `wp_page_menu`, `walk_page_tree`, `walk_page_dropdown_tree`,
//!   `wp_get_attachment_link`, `prepend_attachment`, `get_the_password_form`,
//!   `is_page_template`, `get_post_parent`, `has_post_parent`, revision titles / lists.
//! * [`walker`] — the generic `Walker` trait engine (`walk`, `paged_walk`,
//!   `display_element`, `get_number_of_root_elements`, `unset_children`; all accept
//!   `dyn Walker`) and `WalkerPage`, `WalkerPageDropdown`, `WalkerCategory`,
//!   `WalkerCategoryDropdown`, `get_term_feed_link`; the named-walker registry
//!   (`WalkerRegistry`, `register_page_walker`, `register_term_walker`) that stands in
//!   for walker objects passed in the `walker` argument.
//! * [`callables`] — named callables for PHP callbacks passed as argument values
//!   (`register_callable(b, name, Arc<dyn Fn(&Ctx, &[Value]) -> Value>)`), used by
//!   `wp_generate_tag_cloud()`'s `topic_count_text_callback` /
//!   `topic_count_scale_callback`.
//! * [`author_template`] — `get_the_author`, `the_author`, `get_the_modified_author`,
//!   `get_the_author_meta[_value]`, `the_author_meta`, `get_the_author_link`,
//!   `get_the_author_posts`, `get_the_author_posts_link`, `wp_list_authors`,
//!   `is_multi_author`, `clear_multi_author_cache`, `user_field` (`WP_User::__get`).
//! * [`category_template`] — `get_the_category`, `get_the_category_list`, `the_category`,
//!   `get_category_parents`, `get_term_parents_list`, `has_term` / `has_category` /
//!   `has_tag` / `in_category`, `get_the_terms`, `get_the_term_list`, `the_terms`,
//!   `get_the_tags`, `get_the_tag_list`, `the_tags`, `term_description`,
//!   `category_description`, `tag_description`, `wp_list_categories`,
//!   `wp_dropdown_categories`, `walk_category_tree`, `walk_category_dropdown_tree`,
//!   `wp_tag_cloud`, `wp_generate_tag_cloud`, `default_topic_count_scale`,
//!   `get_edit_term_link`.
//! * [`general_template`] — `wp_get_document_title`, `wp_render_title_tag`, `wp_title`,
//!   `single_post_title`, `post_type_archive_title`, `single_cat_title`,
//!   `single_tag_title`, `single_term_title`, `single_month_title`,
//!   `[get_]the_archive_title`, `[get_]the_archive_description`,
//!   `get_the_post_type_description`, `get_archives_link`, `wp_get_archives`,
//!   `get_calendar`, `delete_get_calendar_cache`, `calendar_week_mod`, the date tags
//!   (`the_date`, `get_the_date`, `[get_]the_modified_date`, `the_time`, `get_the_time`,
//!   `get_post_time`, `get_post_modified_time`, `get_post_datetime`, `get_post_timestamp`,
//!   `[get_]the_modified_time`, `the_weekday`, `the_weekday_date`, `the_date_xml`,
//!   `is_new_day`), `get_search_query`, `the_search_query`, `get_search_form`,
//!   `paginate_links`, `feed_links`, `feed_links_extra`.
//! * [`links`] — URL functions used above: `get_permalink`, `get_permalink_by_id`,
//!   `get_term_link`, `get_category_link`, `get_tag_link`, `get_author_posts_url`,
//!   `get_author_feed_link`, `get_year_link`, `get_month_link`, `get_day_link`,
//!   `get_post_type_archive_link`, `get_pagenum_link`, `user_trailingslashit`,
//!   `post_format_link`, `post_format_request`, the feed links `get_feed_link`,
//!   `get_post_comments_feed_link`, `get_search_link`, `get_search_feed_link`,
//!   `get_search_comments_feed_link`, `get_post_type_archive_feed_link`,
//!   `feed_content_type`.
//!
//! ## Integrator wiring
//!
//! Call [`register`] at boot after rf-l10n, rf-formatting and rf-models. It installs the
//! registries below and these default hooks (default-filters.php):
//! `the_content` → `prepend_attachment` (10), `get_the_excerpt` → `wp_trim_excerpt` (10),
//! `term_link` → `_post_format_link` (10), `request` → `_post_format_request` (10),
//! `wp_head` → `_wp_render_title_tag` (1), `feed_links` (2), `feed_links_extra` (3),
//! `template_redirect` → `wp_old_slug_redirect` (10), `wp_before_include_template` →
//! `wp_start_template_enhancement_output_buffer` (1000),
//! `save_post` / `delete_post` / `update_option_start_of_week` /
//! `update_option_gmt_offset` → `delete_get_calendar_cache`, `transition_post_status` →
//! `__clear_multi_author_cache`. It also installs [`links::get_permalink`] into
//! rf-models' `ContentBridges::get_permalink` when that slot is still empty.
//!
//! Per request the router (rf-rewrite's `WP::main()`) builds the main query with
//! `the_main_query(ctx).query(ctx, &query_vars)` (or `WpQuery::new` +
//! `set_main_query`), calls `set_404` when needed, then [`register_globals`], runs
//! `template_redirect`, then `template_loader(ctx)`; for `TemplateChoice::Template(path)`
//! the front controller renders through `template::include_template(ctx, &path, render)`
//! so the enhancement output buffer starts like in PHP (it is flushed by
//! `ctx.take_output()`).
//!
//! ### Pluggable slots (same-wave crates plug in here; all have working fallbacks)
//!
//! * **Links** — [`links::LinkProvider`] in `links::LinkRegistry`; install with
//!   `links::set_link_provider(b, Arc::new(MyLinks))`. Default `PlainLinks` produces
//!   WordPress' plain permalinks (`?p=1`, `?cat=2`, `?m=202401` ...). rf-rewrite should
//!   override `permalink`, `term_link`, `author_posts_url`, `year/month/day_link`,
//!   `post_type_archive_link`, `pagenum_link`, `term_feed_link`, `author_feed_link`,
//!   `user_trailingslashit`, `using_permalinks`, `use_trailing_slashes`,
//!   `using_index_permalinks`, `pagination_base`. Providers return unfiltered links; the
//!   public functions apply the WordPress filters.
//! * **Templates** — [`template::TemplateResolver`] in `template::TemplateRegistry`;
//!   install with `template::set_template_resolver(b, Arc::new(..))`. It answers
//!   `locate_template(&[names])`, `locate_block_template(path, type, &templates)` and
//!   `page_template_slug`, and `render_template(path, &args)` (renders a located classic
//!   template such as `searchform.php`). Default `NoTemplates` finds nothing (so every
//!   `get_*_template()` returns '' after its filters). rf-theme provides the real one.
//! * **Link provider extras** — besides the URL methods above, rf-rewrite should
//!   override `search_permastruct`, `feed_permastruct`, `comment_feed_permastruct` and
//!   `page_link_raw` (`_get_page_link()`), used by the feed / search link functions.
//! * **Walkers / callables** — `walker::register_page_walker` /
//!   `register_term_walker` and `callables::register_callable` (boot time) for plugins
//!   and themes that pass custom walkers / callbacks by name.
//! * **Theme** — [`bridge::ThemeBridge`] in `bridge::ThemeBridgeRegistry`; install with
//!   `bridge::set_theme_bridge(b, Arc::new(..))`. Theme supports / template / stylesheet /
//!   block-theme flag / theme mods default to rf-themejson + options; media markup
//!   (`wp_get_attachment_image`, video/audio shortcodes), `get_avatar`, admin-bar state
//!   and style enqueueing are fallbacks (empty / false / no-op) for rf-media, rf-theme
//!   and rf-assets to override.

pub mod author_template;
pub mod bridge;
pub mod callables;
pub mod category_template;
pub mod conditionals;
pub mod general_template;
pub mod links;
pub mod post_template;
pub mod query;
pub mod state;
pub mod tax_query;
pub mod template;
pub mod util;
pub mod walker;

pub use query::{PostsResult, QueriedObject, QueryData, QueryFlags, WpQuery};
pub use state::*;

use rf_core::{AppBuilder, Value};

/// Install the crate's registries, the rf-models permalink bridge and the default hooks.
pub fn register(b: &mut AppBuilder) {
    b.registry::<links::LinkRegistry>();
    b.registry::<template::TemplateRegistry>();
    b.registry::<bridge::ThemeBridgeRegistry>();
    b.registry::<walker::WalkerRegistry>();
    b.registry::<callables::CallableRegistry>();
    {
        let cb = b.registry::<rf_models::posts::ContentBridges>();
        if cb.get_permalink.is_none() {
            cb.get_permalink = Some(links::bridge_permalink);
        }
    }
    let h = &mut b.hooks;
    h.add_filter("the_content", "prepend_attachment", 10, |ctx, v, _| {
        Value::String(post_template::prepend_attachment(
            ctx,
            &rf_core::php::to_php_string(&v),
        ))
    });
    h.add_filter("get_the_excerpt", "wp_trim_excerpt", 10, |ctx, v, args| {
        let post = args.first().and_then(rf_models::posts::post_from_value);
        Value::String(post_template::wp_trim_excerpt(
            ctx,
            &rf_core::php::to_php_string(&v),
            post.as_ref(),
        ))
    });
    h.add_filter(
        "term_link",
        "_post_format_link",
        10,
        |ctx, v, args| match args.first().and_then(rf_models::terms::term_from_value) {
            Some(t) => Value::String(links::post_format_link(
                ctx,
                &rf_core::php::to_php_string(&v),
                &t,
            )),
            None => v,
        },
    );
    h.add_filter("request", "_post_format_request", 10, |ctx, v, _| {
        links::post_format_request(ctx, v)
    });
    h.add_action("wp_head", "_wp_render_title_tag", 1, |ctx, _| {
        general_template::wp_render_title_tag(ctx)
    });
    h.add_action("wp_head", "feed_links", 2, |ctx, _| {
        general_template::feed_links(ctx, &Value::Null);
    });
    h.add_action("wp_head", "feed_links_extra", 3, |ctx, _| {
        general_template::feed_links_extra(ctx, &Value::Null);
    });
    h.add_action("template_redirect", "wp_old_slug_redirect", 10, |ctx, _| {
        match conditionals::wp_old_slug_redirect(ctx) {
            Err(rf_core::RfError::Halt(r)) => ctx.exit(Some(*r)),
            Err(e) => tracing::warn!(error = %e, "wp_old_slug_redirect failed"),
            Ok(_) => {}
        }
    });
    for tag in [
        "save_post",
        "delete_post",
        "update_option_start_of_week",
        "update_option_gmt_offset",
    ] {
        h.add_action(tag, "delete_get_calendar_cache", 10, |ctx, _| {
            general_template::delete_get_calendar_cache(ctx)
        });
    }
    h.add_action(
        "wp_before_include_template",
        "wp_start_template_enhancement_output_buffer",
        1000,
        |ctx, _| {
            template::wp_start_template_enhancement_output_buffer(ctx);
        },
    );
    h.add_action(
        "transition_post_status",
        "__clear_multi_author_cache",
        10,
        |ctx, _| author_template::clear_multi_author_cache(ctx),
    );
}
