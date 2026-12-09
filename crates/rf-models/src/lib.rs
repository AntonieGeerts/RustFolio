//! rf-models — WordPress' data layer: posts, post types & statuses, meta, terms &
//! taxonomies, comments, users, roles & capabilities, revisions.
//!
//! Module ownership (two parallel authors):
//! * Content: `types` (shared), `post_types`, `posts`, `meta`, `revisions`, `attachments`.
//! * People/taxonomy: `taxonomies`, `terms`, `comments`, `users`, `roles`, `capabilities`.
//!
//! # Content API (post types, posts, meta, revisions, attachments)
//!
//! Conventions: functions take `&Ctx`; boot-time registration takes `&mut AppBuilder`.
//! WordPress `false`/`null` results are `Option::None`; `WP_Error` results are
//! `RfResult<Result<T, WpError>>` (outer `Err` = database failure). PHP arrays/objects
//! passed to or from hooks are `serde_json::Value`s with the PHP keys. Input data is
//! *unslashed* (the `wp_slash()`/`wp_unslash()` round trip of the PHP API is omitted).
//!
//! * [`post_types`] — `create_initial_post_types` (16 types, 12 statuses),
//!   `register_post_type(b, name, args) -> Result<(), WpError>`, `unregister_post_type`,
//!   `register_post_status(b, name, args)`, `get_post_type_object(ctx, name) -> Option<&PostType>`,
//!   `get_post_types(ctx, &args, op) -> Vec<String>`, `get_post_types_objects`,
//!   `post_type_exists`, `is_post_type_hierarchical`, `is_post_type_viewable`,
//!   `post_type_supports(ctx, type, feature)`, `add_post_type_support(_boot)`,
//!   `remove_post_type_support(_boot)`, `get_all_post_type_supports`,
//!   `get_post_types_by_support`, `get_post_type_capabilities`, `get_post_status_object`,
//!   `get_post_stati(ctx, &args, op)`, `get_post_stati_objects`, `is_post_status_viewable`,
//!   `get_post_statuses`, `get_page_statuses`, `PostType::to_value()` (exact `WP_Post_Type` JSON).
//! * [`posts`] — `get_post(ctx, id) -> RfResult<Option<Post>>`, `get_post_filtered`,
//!   `get_post_field(ctx, field, id, context) -> RfResult<Value>`, `get_post_status`,
//!   `get_post_type`, `get_post_mime_type`, `wp_get_post_parent_id`, `sanitize_post`,
//!   `sanitize_post_field`, `clean_post_cache`, `update_post_cache`, sticky posts
//!   (`is_sticky`, `stick_post`, `unstick_post`), `is_post_publicly_viewable`,
//!   `use_block_editor_for_post(_type)`;
//!   - [`posts::query`]: `get_posts(ctx, &args) -> RfResult<Vec<Post>>`, `PostQuery`
//!     (direct-SQL `WP_Query` subset), `get_children`, `get_pages`, `get_page_by_path`,
//!     `get_page_children`, `get_page_hierarchy`, `get_page_uri`, `get_post_ancestors`,
//!     `get_all_page_ids`, `wp_get_recent_posts`;
//!   - [`posts::insert`]: `wp_insert_post(ctx, &postarr, fire_after_hooks) ->
//!     RfResult<Result<u64, WpError>>`, `wp_update_post`, `wp_unique_post_slug`,
//!     `wp_resolve_post_date`, `wp_publish_post`, `check_and_publish_future_post`,
//!     `wp_transition_post_status`, `wp_after_insert_post`, `wp_set_post_terms`,
//!     `wp_set_post_categories`, `wp_set_post_tags`, `add_ping`, `get_pung`, `get_to_ping`,
//!     `get_enclosed`, `get_permalink` (plain permalinks unless a [`posts::insert::ContentBridges`]
//!     is installed), `get_default_comment_status`;
//!   - [`posts::delete`]: `wp_delete_post(ctx, id, force) -> RfResult<Option<Post>>`,
//!     `wp_trash_post`, `wp_untrash_post`, `wp_trash_post_comments`,
//!     `wp_untrash_post_comments`, `wp_delete_auto_drafts`;
//!   - [`posts::counts`]: `wp_count_posts(ctx, type, perm) -> RfResult<Value>`,
//!     `wp_count_attachments`, `get_post_mime_types`, `wp_match_mime_types`,
//!     `wp_post_mime_type_where`, `get_lastpostdate`, `get_lastpostmodified`,
//!     `wp_get_mime_types`, `wp_get_ext_types`, `get_allowed_mime_types`,
//!     `wp_check_filetype`, `wp_ext2type`;
//!   - [`posts::formats`]: `get_post_format`, `set_post_format`, `has_post_format`,
//!     `get_post_format_strings`, `get_post_format_slugs`;
//!   - [`posts::password`]: `post_password_required(ctx, id) -> RfResult<bool>`,
//!     `phpass_check_password`;
//!   - [`posts::terms_bridge`]: term relationships used by the posts layer
//!     (overridable at boot via `TermsBridge`).
//! * [`meta`] — generic `add_metadata` / `update_metadata` / `delete_metadata` /
//!   `get_metadata` / `metadata_exists` / `*_by_mid` / `update_meta_cache` for post, term,
//!   user and comment meta; `register_meta` / `get_registered_meta_keys` /
//!   `sanitize_meta` / `is_protected_meta`; post wrappers `add_post_meta`,
//!   `get_post_meta(ctx, id, key, single) -> RfResult<Value>`, `update_post_meta`,
//!   `delete_post_meta`, `get_post_custom(_keys|_values)`, `register_post_meta`.
//! * [`revisions`] — `wp_save_post_revision`, `_wp_put_post_revision`,
//!   `wp_get_post_revisions`, `wp_get_post_revision`, `wp_is_post_revision`,
//!   `wp_is_post_autosave`, `wp_get_post_autosave`, `wp_restore_post_revision`,
//!   `wp_delete_post_revision`, `wp_revisions_to_keep`, `wp_revisions_enabled`,
//!   `wp_get_latest_revision_id_and_total_count`, revisioned meta helpers.
//! * [`attachments`] — `wp_upload_dir(ctx, time, create) -> UploadDir`, `wp_get_upload_dir`,
//!   `get_attached_file`, `update_attached_file`, `wp_get_attachment_metadata`,
//!   `wp_update_attachment_metadata`, `wp_get_attachment_url`, `wp_get_attachment_caption`,
//!   `wp_attachment_is(_image)`, `wp_insert_attachment`, `wp_delete_attachment`,
//!   `image_downsize`, `wp_get_attachment_image_src(ctx, id, &ImageSize) -> Option<ImageSrc>`,
//!   `image_get_intermediate_size`, `wp_constrain_dimensions`,
//!   `wp_get_registered_image_subsizes`, `add_image_size`, `get_post_thumbnail_id`,
//!   `has_post_thumbnail`, `set_post_thumbnail`, `delete_post_thumbnail`.
//!
//! # People/taxonomy API (taxonomies, terms, comments, users, roles, capabilities)
//!
//! Same conventions as above. By-reference hooks (`pre_get_users`, `pre_user_query`,
//! `parse_term_query`, `pre_get_terms`, `parse_comment_query`, `pre_get_comments`) are
//! emulated as filters over `{"query_vars": {...}}` state objects.
//!
//! * [`taxonomies`] — per-request `WP_Taxonomy` objects (`Rc<Taxonomy>`, exact PHP props
//!   in `Taxonomy::props`): `create_initial_taxonomies`, `register_taxonomy(ctx, name,
//!   &object_type, &args) -> Result<Rc<Taxonomy>, WpError>`, `register_taxonomy_boot(b, ..)`,
//!   `unregister_taxonomy`, `get_taxonomy(ctx, name) -> Option<Rc<Taxonomy>>`,
//!   `taxonomy_exists`, `is_taxonomy_hierarchical`, `is_taxonomy_viewable`,
//!   `get_taxonomies(ctx, &args, op) -> Vec<String>`, `get_taxonomies_objects`,
//!   `get_object_taxonomies(ctx, &[type]) -> Vec<String>`, `get_object_taxonomies_objects`,
//!   `get_post_object_taxonomies`, `get_attachment_taxonomies`,
//!   `register_taxonomy_for_object_type`, `unregister_taxonomy_from_object_type`,
//!   `is_object_in_taxonomy`, `get_taxonomy_labels`, `taxonomy_to_value` (exact JSON).
//! * [`terms`] — `get_term(ctx, id, tax) -> RfResult<Option<Term>>`, `get_term_full`
//!   (WP_Error + filter context), `get_term_by(ctx, field, &value, tax)`, `get_term_field`,
//!   `term_exists(ctx, &term, tax, parent) -> RfResult<Option<TermExists>>`,
//!   `wp_insert_term(ctx, name, tax, &args) -> RfResult<Result<(term_id, tt_id), WpError>>`,
//!   `wp_update_term`, `wp_delete_term(ctx, id, tax, &args) -> RfResult<Result<bool, WpError>>`,
//!   `wp_delete_category`, `wp_unique_term_slug`, `get_term_children`, `get_ancestors`,
//!   `term_is_ancestor_of`, `wp_count_terms`, `get_objects_in_term`,
//!   `wp_get_object_terms(ctx, &ids, &taxes, &args) -> RfResult<Result<TermsResult, WpError>>`,
//!   `wp_set_object_terms(ctx, id, &terms, tax, append)`, `wp_add_object_terms`,
//!   `wp_remove_object_terms`, `wp_delete_object_term_relationships`, `is_object_in_term`,
//!   `wp_update_term_count(_now)`, `wp_defer_term_counting`, term caches
//!   (`clean_term_cache`, `update_term_cache`, `get_object_term_cache`,
//!   `update_object_term_cache`, `clean_object_term_cache`), shared-term splitting,
//!   post helpers (`get_the_terms`, `has_term`, `has_category`, `has_tag`,
//!   `get_the_category`, `get_the_tags`, `wp_get_post_terms`, `wp_get_post_categories`,
//!   `wp_get_post_tags`, `wp_set_post_terms`, `wp_set_post_tags`, `wp_set_post_categories`),
//!   category.php (`get_categories`, `get_category`, `get_category_by_path`,
//!   `get_category_by_slug`, `get_cat_ID`, `get_cat_name`, `cat_is_ancestor_of`, `get_tags`,
//!   `get_tag`), term meta (`add_term_meta`, `get_term_meta`, `update_term_meta`,
//!   `delete_term_meta`, `has_term_meta`, `update_termmeta_cache`);
//!   - [`terms::query`]: `TermQuery` (`WP_Term_Query`), `TermsResult`,
//!     `get_terms(ctx, &args) -> RfResult<Result<TermsResult, WpError>>`, `get_terms_list`.
//! * [`comments`] — `get_comment(ctx, id) -> RfResult<Option<Comment>>`, `get_comment_array`,
//!   `comment_to_value`/`comment_from_value`, `comment_get_children`, `comment_post_field`,
//!   `wp_insert_comment(ctx, &data) -> RfResult<u64>`, `wp_new_comment(ctx, &data, wp_error)
//!   -> RfResult<Result<u64, WpError>>`, `wp_filter_comment`, `wp_allow_comment`,
//!   `check_comment`, `wp_check_comment_data`, `wp_check_comment_disallowed_list`,
//!   `wp_check_comment_flood`, `wp_throttle_comment_flood`,
//!   `wp_check_comment_data_max_lengths`, `wp_get_comment_fields_max_lengths`,
//!   `wp_update_comment`, `wp_delete_comment`, `wp_trash_comment`, `wp_untrash_comment`,
//!   `wp_spam_comment`, `wp_unspam_comment`, `wp_set_comment_status`,
//!   `wp_get_comment_status`, `wp_transition_comment_status`, `get_comment_statuses`,
//!   `get_comment_count`, `wp_count_comments`, `get_approved_comments`,
//!   `get_lastcommentmodified`, `wp_update_comment_count(_now)`, `wp_defer_comment_counting`,
//!   `get_comment_pages_count`, `get_page_of_comment`, `separate_comments`, comment meta
//!   (`add_comment_meta`, `get_comment_meta`, `update_comment_meta`, `delete_comment_meta`),
//!   caches (`clean_comment_cache`, `update_comment_cache`, `_prime_comment_caches`),
//!   cookies (`wp_set_comment_cookies`, `sanitize_comment_cookies`,
//!   `wp_get_current_commenter`, `wp_get_unapproved_comment_author_email`),
//!   `comments_open`, `pings_open`, `_close_comments_for_old_post(s)`, `is_email`,
//!   `wp_handle_comment_submission(ctx, &post) -> RfResult<Result<Comment, WpError>>`;
//!   - [`comments::query`]: `CommentQuery` (`WP_Comment_Query`), `CommentsResult`,
//!     `ThreadedComment`, `get_comments(ctx, &args) -> RfResult<CommentsResult>`.
//! * [`users`] — `get_userdata(ctx, id) -> RfResult<Option<User>>`, `get_user_by`,
//!   `wp_get_current_user`, `wp_set_current_user`, `get_current_user_id`,
//!   `is_user_logged_in`, `wp_insert_user(ctx, &data) -> RfResult<Result<u64, WpError>>`,
//!   `wp_update_user`, `wp_create_user`, `wp_delete_user`, `username_exists`,
//!   `email_exists`, `validate_username`, `sanitize_user_field`, user meta
//!   (`get_user_meta`, `add_user_meta`, `update_user_meta`, `delete_user_meta`), user options,
//!   role/cap mutation (`user_add_role`, `user_set_role`, `user_remove_role`,
//!   `user_add_cap`, `user_remove_cap`), `count_users`, `count_user_posts`,
//!   `count_many_users_posts`, `get_posts_by_author_sql`, `clean_user_cache`;
//!   - [`users::query`]: `UserQuery` (`WP_User_Query`), `UserQueryResult`,
//!     `get_users(ctx, &args) -> RfResult<UserQueryResult>`;
//!   - [`users::meta_query`]: `MetaQuery` (`WP_Meta_Query`);
//!     [`users::date_query`]: `DateQuery` (`WP_Date_Query`);
//!     [`users::date_create`]: `date_create_at(input, now, &site_offset)` — a PHP
//!     `date_create()`/timelib relative-format parser used by `WP_Date_Query`
//!     (override with the `DateCreateBridge` registry entry).
//!   - [`users::util`]: `esc_html(ctx, s)` / `esc_attr(ctx, s)` / `esc_js(ctx, s)` (filtered).
//!   - [`terms`] registers `_post_format_get_term` / `_post_format_get_terms` /
//!     `_post_format_wp_get_object_terms` (post-format term names).
//! * [`roles`] — `Roles` (`WP_Roles`), `Role` (`WP_Role`), `wp_roles(ctx)`, `get_role`,
//!   `add_role`, `remove_role`, `get_role_names`, `translate_user_role`.
//! * [`capabilities`] — `map_meta_cap(ctx, cap, user_id, &args) -> Vec<String>`,
//!   `user_has_cap`, `user_can(ctx, user_id, cap, &args) -> bool`, `user_can_obj`,
//!   `current_user_can(ctx, cap, &args)`, `current_user_can_for_site`, `author_can`,
//!   `is_super_admin`, `grant_super_admin`, `revoke_super_admin`,
//!   `wp_maybe_grant_install_languages_cap`, `wp_maybe_grant_resume_extensions_caps`,
//!   `wp_maybe_grant_site_health_caps`.
#![allow(clippy::result_large_err, clippy::type_complexity, clippy::if_same_then_else)]

//!
//! # Wave-2 additions (all additive; verified against PHP in `tests/wave2_fixes.rs`)
//!
//! * [`posts::insert::ContentBridges`]: every slot also has a closure form (`permalink`,
//!   `theme_supports`, `page_templates`; the old `fn` fields still work) plus `get_posts`
//!   (rf-query's `WP_Query`-based `get_posts()`; [`posts::query::get_posts`] routes through
//!   it, `get_posts_direct` is the SQL fallback), `global_post` (the loop's `$post`, used by
//!   [`posts::get_post_or_global`], `get_post_custom*( 0 )`, `get_page_template_slug( 0 )`,
//!   `get_permalink( 0 )` ...) and `content_width` (`image_constrain_size_for_editor()`).
//!   `posts::get_post(ctx, 0)` deliberately keeps `WP_Post::get_instance( 0 )` semantics
//!   (`None`); call `get_post_or_global` where PHP passes an empty `$post`.
//! * Plain-permalink fallback = PHP: `?p=` for every built-in type, front page →
//!   `home_url( '/' )`, `_get_page_link` / `page_link`, unencoded hierarchical query-var
//!   slugs, `wp_force_plain_post_permalink()` via `current_user_can( 'read_post' )`.
//! * [`posts::query::PostQuery`]: `tax_query` (`WP_Tax_Query`), `tag` / `tag_id`, search `s`.
//! * [`posts::extras`]: `get_page_template_slug`, `wp_check_post_lock`,
//!   `get_default_post_to_edit` (+ `DefaultPostToEdit::to_value`),
//!   `wp_queue_posts_for_term_meta_lazyload`, `update_menu_item_cache`.
//! * [`comments::template`]: `get_comment_author(_url|_link)`, `get_comment_excerpt`,
//!   `get_comment_class`, `comment_class`, `get_comment_type`, `get_comment_link`,
//!   `get_comment_pages_count_full` (`$wp_query` fallbacks).
//! * [`bookmarks`]: `get_bookmark`, `get_bookmark_field`, `sanitize_bookmark(_field)`.
//! * Users: `User::to_value_ctx` (= `json_encode( $user )`, also used for hook arguments),
//!   `is_user_member_of_blog`, `wp_register_persisted_preferences_meta` (boot).
//!   Password / e-mail change notifications are sent by rf-login
//!   (`register_user_update_emails`); `wp_update_user` only runs the filters.
//! * Attachments: `image_resize_dimensions`, `wp_get_original_image_path`.
//! * Revisions: `_wp_put_post_revision_array` (a post given as an array, as REST does).
//! * Translated names through the gettext filters (`rf_core::l10n`):
//!   `get_post_statuses_i18n`, `get_page_statuses_i18n`, `get_post_format_strings_i18n`,
//!   `get_post_format_string_i18n`, `translate_user_role_i18n`; the registered
//!   `_post_format_*` term filters translate too.
//! * Terms: `wp_insert_term` / `wp_update_term` keep PHP's slashed-input contract; RustFolio
//!   callers with unslashed data use `wp_insert_term_unslashed` / `wp_update_term_unslashed`.
//!   `get_term_from_object` resets `filter` like `WP_Term::filter()`.
//! * `PostType::labels_value` (null labels kept), `PostType::rewrite_for` / `to_value_ctx`
//!   (the `rewrite` arg is resolved only in wp-admin or with pretty permalinks).
//! * Request-level constants go through `Ctx::defined` / `Ctx::constant_bool`
//!   (`XMLRPC_REQUEST` in `_publish_post_hook`, `WP_IMPORTING`, `DOING_AUTOSAVE`,
//!   `DISALLOW_*`); cron uses `rf_core::cron` (`posts::cron` are thin wrappers).
//! * Comment `wp_die()` paths (duplicate / flood with `$wp_error = false`) halt through
//!   `rf_core::http_api::wp_die` when a `WpDieHandler` is installed.
//! * Not here (need rf-l10n date formatting): `get_post_time` / `get_the_date` /
//!   `get_the_time`.

pub mod types;

pub mod attachments;
pub mod bookmarks;
pub mod meta;
pub mod post_types;
pub mod posts;
pub mod revisions;

pub mod capabilities;
pub mod comments;
pub mod roles;
pub mod taxonomies;
pub mod terms;
pub mod users;

pub use types::*;

use rf_core::AppBuilder;

/// Install registries (post types, statuses, taxonomies, roles) and hooks at boot.
pub fn register(b: &mut AppBuilder) {
    post_types::register(b);
    taxonomies::register(b);
    roles::register(b);
    capabilities::register(b);
    terms::register(b);
    comments::register(b);
    users::register(b);
}
