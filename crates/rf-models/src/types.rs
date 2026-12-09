//! Shared model types (`WP_Post`, `WP_User`, `WP_Term`, `WP_Comment`, `WP_Post_Type`,
//! `WP_Taxonomy`, post statuses) and their boot-time registries.
//!
//! Field names mirror the database columns / PHP properties (`ID` → `id`, `comment_ID` →
//! `comment_id`). Date fields are MySQL `Y-m-d H:i:s` strings exactly as stored.

use indexmap::IndexMap;
use rf_core::{DbRow, Value};
use serde::{Deserialize, Serialize};
use serde_json::Map;

/// `WP_Post`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Post {
    pub id: u64,
    pub post_author: u64,
    pub post_date: String,
    pub post_date_gmt: String,
    pub post_content: String,
    pub post_title: String,
    pub post_excerpt: String,
    pub post_status: String,
    pub comment_status: String,
    pub ping_status: String,
    pub post_password: String,
    pub post_name: String,
    pub to_ping: String,
    pub pinged: String,
    pub post_modified: String,
    pub post_modified_gmt: String,
    pub post_content_filtered: String,
    pub post_parent: u64,
    pub guid: String,
    pub menu_order: i64,
    pub post_type: String,
    pub post_mime_type: String,
    pub comment_count: i64,
    /// Sanitization context (`raw`, `edit`, `db`, `display` ...), like `$post->filter`.
    pub filter: String,
}

impl Post {
    /// Build from a `wp_posts` row.
    pub fn from_row(r: &DbRow) -> Post {
        Post {
            id: r.u64("ID"),
            post_author: r.u64("post_author"),
            post_date: r.s("post_date").into(),
            post_date_gmt: r.s("post_date_gmt").into(),
            post_content: r.s("post_content").into(),
            post_title: r.s("post_title").into(),
            post_excerpt: r.s("post_excerpt").into(),
            post_status: r.s("post_status").into(),
            comment_status: r.s("comment_status").into(),
            ping_status: r.s("ping_status").into(),
            post_password: r.s("post_password").into(),
            post_name: r.s("post_name").into(),
            to_ping: r.s("to_ping").into(),
            pinged: r.s("pinged").into(),
            post_modified: r.s("post_modified").into(),
            post_modified_gmt: r.s("post_modified_gmt").into(),
            post_content_filtered: r.s("post_content_filtered").into(),
            post_parent: r.u64("post_parent"),
            guid: r.s("guid").into(),
            menu_order: r.i64("menu_order"),
            post_type: r.s("post_type").into(),
            post_mime_type: r.s("post_mime_type").into(),
            comment_count: r.i64("comment_count"),
            filter: "raw".into(),
        }
    }
    /// As a PHP-like object with the original property names (`ID`, `post_author` as string ...).
    pub fn to_value(&self) -> Value {
        serde_json::json!({
            "ID": self.id, "post_author": self.post_author.to_string(), "post_date": self.post_date,
            "post_date_gmt": self.post_date_gmt, "post_content": self.post_content, "post_title": self.post_title,
            "post_excerpt": self.post_excerpt, "post_status": self.post_status, "comment_status": self.comment_status,
            "ping_status": self.ping_status, "post_password": self.post_password, "post_name": self.post_name,
            "to_ping": self.to_ping, "pinged": self.pinged, "post_modified": self.post_modified,
            "post_modified_gmt": self.post_modified_gmt, "post_content_filtered": self.post_content_filtered,
            "post_parent": self.post_parent, "guid": self.guid, "menu_order": self.menu_order,
            "post_type": self.post_type, "post_mime_type": self.post_mime_type,
            "comment_count": self.comment_count.to_string(), "filter": self.filter
        })
    }
}

/// `WP_User` (data + roles/caps resolved for the current site).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: u64,
    pub user_login: String,
    pub user_pass: String,
    pub user_nicename: String,
    pub user_email: String,
    pub user_url: String,
    pub user_registered: String,
    pub user_activation_key: String,
    pub user_status: i64,
    pub display_name: String,
    /// Role slugs from `{prefix}capabilities` that are registered roles.
    pub roles: Vec<String>,
    /// Raw `{prefix}capabilities` meta (roles and individually granted caps).
    pub caps: IndexMap<String, bool>,
    /// All capabilities: role caps merged with individual caps (`$user->allcaps`).
    pub allcaps: IndexMap<String, bool>,
}

impl User {
    pub fn from_row(r: &DbRow) -> User {
        User {
            id: r.u64("ID"),
            user_login: r.s("user_login").into(),
            user_pass: r.s("user_pass").into(),
            user_nicename: r.s("user_nicename").into(),
            user_email: r.s("user_email").into(),
            user_url: r.s("user_url").into(),
            user_registered: r.s("user_registered").into(),
            user_activation_key: r.s("user_activation_key").into(),
            user_status: r.i64("user_status"),
            display_name: r.s("display_name").into(),
            ..Default::default()
        }
    }
    /// `$user->exists()`.
    pub fn exists(&self) -> bool {
        self.id > 0
    }
    /// `$user->has_cap()` on resolved primitive caps (no meta-cap mapping).
    pub fn has_primitive_cap(&self, cap: &str) -> bool {
        self.allcaps.get(cap).copied().unwrap_or(false)
    }
}

/// `WP_Term` (term + term_taxonomy row).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Term {
    pub term_id: u64,
    pub name: String,
    pub slug: String,
    pub term_group: i64,
    pub term_taxonomy_id: u64,
    pub taxonomy: String,
    pub description: String,
    pub parent: u64,
    pub count: i64,
    pub filter: String,
    /// `object_id` (set by `wp_get_object_terms( ..., fields => 'all_with_object_id' )`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_id: Option<u64>,
}

impl Term {
    pub fn from_row(r: &DbRow) -> Term {
        Term {
            term_id: r.u64("term_id"),
            name: r.s("name").into(),
            slug: r.s("slug").into(),
            term_group: r.i64("term_group"),
            term_taxonomy_id: r.u64("term_taxonomy_id"),
            taxonomy: r.s("taxonomy").into(),
            description: r.s("description").into(),
            parent: r.u64("parent"),
            count: r.i64("count"),
            filter: "raw".into(),
            object_id: r.get("object_id").and_then(|v| v.parse().ok()),
        }
    }
}

/// `WP_Comment`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub comment_id: u64,
    pub comment_post_id: u64,
    pub comment_author: String,
    pub comment_author_email: String,
    pub comment_author_url: String,
    pub comment_author_ip: String,
    pub comment_date: String,
    pub comment_date_gmt: String,
    pub comment_content: String,
    pub comment_karma: i64,
    /// `comment_approved`: "0", "1", "spam", "trash", "post-trashed".
    pub comment_approved: String,
    pub comment_agent: String,
    pub comment_type: String,
    pub comment_parent: u64,
    pub user_id: u64,
}

impl Comment {
    pub fn from_row(r: &DbRow) -> Comment {
        Comment {
            comment_id: r.u64("comment_ID"),
            comment_post_id: r.u64("comment_post_ID"),
            comment_author: r.s("comment_author").into(),
            comment_author_email: r.s("comment_author_email").into(),
            comment_author_url: r.s("comment_author_url").into(),
            comment_author_ip: r.s("comment_author_IP").into(),
            comment_date: r.s("comment_date").into(),
            comment_date_gmt: r.s("comment_date_gmt").into(),
            comment_content: r.s("comment_content").into(),
            comment_karma: r.i64("comment_karma"),
            comment_approved: r.s("comment_approved").into(),
            comment_agent: r.s("comment_agent").into(),
            comment_type: r.s("comment_type").into(),
            comment_parent: r.u64("comment_parent"),
            user_id: r.u64("user_id"),
        }
    }
}

/// `WP_Post_Type`. Typed fields for what RustFolio uses; every registration arg is
/// also kept verbatim in `args` (labels and caps are fully resolved like WordPress does).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PostType {
    pub name: String,
    pub label: String,
    /// Resolved labels (`get_post_type_labels()`), e.g. `name`, `singular_name`, `add_new_item` ...
    pub labels: IndexMap<String, String>,
    pub description: String,
    pub public: bool,
    pub hierarchical: bool,
    pub exclude_from_search: bool,
    pub publicly_queryable: bool,
    pub show_ui: bool,
    /// bool or parent menu slug.
    pub show_in_menu: Value,
    pub show_in_nav_menus: bool,
    pub show_in_admin_bar: bool,
    pub menu_position: Option<i64>,
    pub menu_icon: Option<String>,
    /// e.g. `["post","posts"]`.
    pub capability_type: Vec<String>,
    pub map_meta_cap: bool,
    /// Resolved capability map (`get_post_type_capabilities()`): `edit_post` → `edit_post`, `edit_posts` → ...
    pub cap: IndexMap<String, String>,
    /// Supported features (`post_type_supports`), feature → args (`true` when no args).
    pub supports: IndexMap<String, Value>,
    pub taxonomies: Vec<String>,
    /// bool or archive slug.
    pub has_archive: Value,
    /// false or rewrite args object (`slug`, `with_front`, `pages`, `feeds`, `ep_mask`),
    /// resolved as in wp-admin / with pretty permalinks (see `PostType::rewrite_for`).
    pub rewrite: Value,
    /// The `rewrite` registration argument before resolution (`true`, the given array or
    /// `false`); `null` for types not built by `register_post_type`.
    #[serde(default)]
    pub rewrite_raw: Value,
    /// false or the query var.
    pub query_var: Value,
    pub can_export: bool,
    pub delete_with_user: Option<bool>,
    pub template: Value,
    pub template_lock: Value,
    pub builtin: bool,
    pub edit_link: String,
    pub show_in_rest: bool,
    pub rest_base: String,
    pub rest_namespace: String,
    pub rest_controller_class: String,
    pub autosave_rest_controller_class: String,
    pub revisions_rest_controller_class: String,
    pub late_route_registration: bool,
    pub embeddable: bool,
    /// Original registration args (after defaults), for anything not typed above.
    pub args: Map<String, Value>,
}

/// Registered post statuses (`register_post_status`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PostStatus {
    pub name: String,
    pub label: String,
    /// `label_count` singular/plural templates, e.g. ("Published <span class=\"count\">(%s)</span>", ...).
    pub label_count: (String, String),
    pub exclude_from_search: bool,
    pub builtin: bool,
    pub public: bool,
    pub internal: bool,
    pub protected: bool,
    pub private: bool,
    pub publicly_queryable: bool,
    pub show_in_admin_status_list: bool,
    pub show_in_admin_all_list: bool,
    pub date_floating: bool,
    /// Extra (non-standard) registration args, kept as dynamic properties.
    #[serde(default)]
    pub extra: Map<String, Value>,
}

/// `WP_Taxonomy`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Taxonomy {
    pub name: String,
    pub label: String,
    pub labels: IndexMap<String, String>,
    pub description: String,
    pub public: bool,
    pub publicly_queryable: bool,
    pub hierarchical: bool,
    pub show_ui: bool,
    pub show_in_menu: bool,
    pub show_in_nav_menus: bool,
    pub show_tagcloud: bool,
    pub show_in_quick_edit: bool,
    pub show_admin_column: bool,
    /// Meta box callback name (`post_categories_meta_box`, `post_tags_meta_box`) or false.
    pub meta_box_cb: Value,
    pub object_type: Vec<String>,
    /// Resolved caps: `manage_terms`, `edit_terms`, `delete_terms`, `assign_terms`.
    pub cap: IndexMap<String, String>,
    pub rewrite: Value,
    pub query_var: Value,
    pub update_count_callback: String,
    pub show_in_rest: bool,
    pub rest_base: String,
    pub rest_namespace: String,
    pub rest_controller_class: String,
    pub default_term: Value,
    pub sort: Option<bool>,
    pub builtin: bool,
    pub args: Map<String, Value>,
    /// All `WP_Taxonomy` properties in PHP declaration order (plus dynamic ones), with
    /// exact PHP values (e.g. `null` labels); see `crate::taxonomies::taxonomy_to_value`.
    #[serde(default)]
    pub props: Map<String, Value>,
}

/// Boot-time post type registry (`$wp_post_types`), in registration order.
#[derive(Debug, Clone, Default)]
pub struct PostTypeRegistry {
    pub types: IndexMap<String, PostType>,
}

/// Boot-time post status registry (`$wp_post_statuses`).
#[derive(Debug, Clone, Default)]
pub struct PostStatusRegistry {
    pub statuses: IndexMap<String, PostStatus>,
}

/// Boot-time taxonomy registry (`$wp_taxonomies`).
#[derive(Debug, Clone, Default)]
pub struct TaxonomyRegistry {
    pub taxonomies: IndexMap<String, Taxonomy>,
}

/// Registered post meta / term meta / user meta keys (`register_meta`), keyed by
/// object type ("post", "term", "user", "comment") then subtype ("" = all) then key.
#[derive(Debug, Clone, Default)]
pub struct MetaRegistry {
    pub keys: IndexMap<String, IndexMap<String, IndexMap<String, RegisteredMeta>>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RegisteredMeta {
    /// "string", "boolean", "integer", "number", "array", "object".
    pub r#type: String,
    pub description: String,
    pub single: bool,
    pub default: Value,
    /// false, true, or REST schema args.
    pub show_in_rest: Value,
    pub revisions_enabled: bool,
    /// `label` registration arg.
    #[serde(default)]
    pub label: String,
    /// Whether a `default` was registered (`array_key_exists( 'default', $args )`).
    #[serde(default)]
    pub has_default: bool,
}
