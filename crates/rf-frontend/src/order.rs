//! WordPress' order of the front-end hook callbacks.
//!
//! WordPress registers the default callbacks of `wp_head`, `wp_footer`, `wp_enqueue_scripts`
//! and `template_redirect` from one file (default-filters.php, plus a few class `add_hooks()`),
//! so callbacks of the same priority run in that file's order. RustFolio's crates register
//! them crate by crate; [`sort_front_hooks`] restores WordPress' order within each priority.
//! Callbacks not listed keep their relative order after the listed ones of their priority.

use rf_core::Hooks;

/// `(tag, callback ids in WordPress order)`, as `$wp_filter` holds them after `wp_loaded` on a
/// front-end request of WordPress 7.1.5 (default-filters.php order).
pub const FRONT_HOOK_ORDER: &[(&str, &[&str])] = &[
    (
        "wp_head",
        &[
            "wp_enqueue_img_auto_sizes_contain_css_fix",
            "_wp_render_title_tag",
            "wp_enqueue_scripts",
            "wp_preload_resources",
            "wp_robots",
            "wp_post_preview_js",
            "wp_print_auto_sizes_contain_css_fix",
            "wp_maybe_inline_styles",
            "wp_resource_hints",
            "feed_links",
            "feed_links_extra",
            "wp_oembed_add_discovery_links",
            "print_emoji_detection_script",
            "wp_print_styles",
            "wp_print_head_scripts",
            "rest_output_link_wp_head",
            "rsd_link",
            "locale_stylesheet",
            "wp_generator",
            "rel_canonical",
            "wp_shortlink_wp_head",
            "_custom_logo_header_styles",
            "wp_oembed_add_discovery_links@10",
            "wp_oembed_add_host_js",
            "WP_Script_Modules::print_import_map",
            "WP_Script_Modules::print_head_enqueued_script_modules",
            "WP_Script_Modules::print_script_module_preloads",
            "wp_print_font_faces",
            "wp_site_icon",
            "wp_custom_css_cb",
        ],
    ),
    (
        "wp_footer",
        &[
            "wp_enqueue_global_styles",
            "wp_enqueue_stored_styles",
            "wp_maybe_inline_styles",
            "wp_print_speculation_rules",
            "the_block_template_skip_link",
            "WP_Duotone::output_footer_assets",
            "WP_Script_Modules::print_enqueued_script_modules",
            "WP_Script_Modules::print_script_module_data",
            "wp_print_footer_scripts",
            "WP_Script_Modules::print_a11y_script_module_html",
            "WP_Script_Modules::print_script_module_translations",
            "wp_admin_bar_render",
        ],
    ),
    (
        "wp_enqueue_scripts",
        &[
            "wp_enqueue_block_style_variation_styles",
            "wp_enqueue_block_custom_css",
            "WP_Duotone::output_block_styles",
            "wp_enqueue_emoji_styles",
            "wp_common_block_scripts_and_styles",
            "wp_enqueue_classic_theme_styles",
            "wp_enqueue_global_styles",
            "wp_enqueue_stored_styles",
            "wp_enqueue_admin_bar_bump_styles",
            "wp_enqueue_admin_bar_header_styles",
            "wp_enqueue_block_template_skip_link",
            "WP_Duotone::output_global_styles",
            "wp_localize_jquery_ui_datepicker",
        ],
    ),
    (
        "embed_head",
        &[
            "enqueue_embed_scripts",
            "wp_enqueue_embed_styles",
            "print_emoji_detection_script",
            "print_embed_styles",
            "wp_robots",
            "rel_canonical",
            "wp_print_head_scripts",
            "wp_print_styles",
            "locale_stylesheet",
        ],
    ),
    (
        "embed_footer",
        &[
            "print_embed_sharing_dialog",
            "print_embed_scripts",
            "wp_print_footer_scripts",
        ],
    ),
    // default-filters.php: wptexturize, wpautop, shortcode_unautop, prepend_attachment, then
    // wp_replace_insecure_home_url (added by a later block of the file).
    (
        "the_content",
        &[
            "wptexturize",
            "wpautop",
            "shortcode_unautop",
            "prepend_attachment",
            "wp_replace_insecure_home_url",
        ],
    ),
    (
        "template_redirect",
        &[
            "_wp_admin_bar_init",
            "wp_old_slug_redirect",
            "redirect_canonical",
            "WP_Sitemaps::render_sitemaps",
            "rest_output_link_header",
            "wp_shortlink_header",
            "wp_redirect_admin_locations",
        ],
    ),
];

/// Sort `tag`'s callbacks so that, within each priority, the ids of `order` come first in
/// that order, followed by the other callbacks in their current order. Priorities are kept.
/// An `id@priority` entry ranks the callback registered at that priority (for ids hooked at
/// several priorities); a plain `id` entry ranks it at any priority.
pub fn sort_hook(hooks: &mut Hooks, tag: &str, order: &[&str]) {
    let entries = hooks.callbacks(tag);
    if entries.is_empty() {
        return;
    }
    let rank = |id: &str, priority: i32| {
        let at = format!("{id}@{priority}");
        order
            .iter()
            .position(|o| *o == at)
            .or_else(|| order.iter().position(|o| *o == id))
            .unwrap_or(usize::MAX)
    };
    let mut sorted = entries.clone();
    // Stable sort: unknown ids (rank MAX) keep their relative order.
    sorted.sort_by_key(|e| (e.priority, rank(&e.id, e.priority)));
    let same = sorted
        .iter()
        .zip(entries.iter())
        .all(|(a, b)| a.id == b.id && a.priority == b.priority);
    if same {
        return;
    }
    hooks.remove_all(tag, None);
    for e in sorted {
        hooks.add_filter_arc(tag, &e.id, e.priority, e.cb);
    }
}

/// Apply [`FRONT_HOOK_ORDER`] to the boot hooks.
pub fn sort_front_hooks(hooks: &mut Hooks) {
    for (tag, order) in FRONT_HOOK_ORDER {
        sort_hook(hooks, tag, order);
    }
}
