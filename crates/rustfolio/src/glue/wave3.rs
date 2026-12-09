//! Wave-3 wiring: the slots the wave-3 crates expose to each other (a wave-3 crate never
//! depends on another one) and the wave-1/2 slots only a wave-3 crate can fill.
//!
//! | Slot (crate) | Implementation |
//! |---|---|
//! | `rf_frontend::FrontendSlots` | [`crate::bootstrap::set_rest_request`], [`crate::glue::sync_query_flags`], [`crate::dispatch::error_response`] |
//! | `rf_blocklib_content::ContentBlockSlots` `comment_form` / `comments_template` | rf-frontend comment-template.php (`comment_form()`, `comments_template( '/comments.php' )`) |
//! | `rf_blocklib_content::ContentBlockSlots::get_icon_content` | rf-rest-site's icons registry (`WP_Icons_Registry`, one registry for `core/icon` and REST) |
//! | `rf_blocklib_site::SiteBlockSlots::classic_menu_to_blocks` | `rf_widgets::nav_menu::classic_menu_to_blocks` |
//! | `rf_rest_site::misc::NavigationFallbackSlot` | `WP_Navigation_Fallback::create_classic_menu_fallback()` (rf-blocklib-site) |
//! | `rf_rest_site::nav_menu::NavMenusSlot` | rf-widgets `$_wp_registered_nav_menus` (`register_nav_menus()` …) |
//! | `rf_rest_site::widgets::WidgetsSlot` | [`WidgetsRuntime`] over rf-widgets (`$wp_registered_*`, `$wp_widget_factory`) |
//! | `rf_rest_site::site_health::SiteHealthSlot` | [`SiteHealth`] over `rf_admin_site::site_health::SiteHealthTests` |
//! | `rf_widgets::slots::WidgetsSlots` `wp_enqueue_editor` / `wp_enqueue_code_editor` | rf-admin-content `wp_enqueue_editor()`, rf-admin-site `wp_enqueue_code_editor()` |
//! | `rf_admin_content::slots::ContentSlots` `setup_nav_menu_item` / `rss_output` | rf-widgets `wp_setup_nav_menu_item()`, `wp_widget_rss_output()` |
//! | `rf_admin_site::customize::CustomizeNavMenusSlot` | rf-widgets `get_registered_nav_menus()` |
//! | `rf_rest::bridges::RestBridges::sample_permalink` | rf-admin-content `get_sample_permalink()` |
//! | `rf_login::bridges::LoginBridges::main_query_post_id` | `rf_frontend::controller::trackback_main_query_post_id` (runs `wp( 'tb=1' )` for a direct wp-trackback.php request) |
//! | `_delete_option_fresh_site` (default-filters.php, non-REST actions) | ported here ([`delete_option_fresh_site`]) |
//!
//! Slots a test already filled through `register_all_with` are kept (only empty slots are
//! filled), so a test can substitute an implementation.
//!
//! Left empty on purpose (plain-WordPress fallbacks): rf-widgets / rf-blocklib-query
//! `fetch_feed` (no SimplePie port; both crates ship a SimplePie-like fallback),
//! rf-admin-content `widgets_screen` / `nav_menus_screen` / `add_menu_item` (the classic
//! screens are not ported), the Customizer slots of rf-widgets.

use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use std::sync::Arc;

/// Install every wave-3 slot (called by [`crate::glue::wire`] after the wave-2 wiring).
pub fn wire(b: &mut AppBuilder) {
    wire_frontend(b);
    wire_blocklib(b);
    wire_rest_site(b);
    wire_widgets(b);
    wire_admin(b);
    wire_default_filters(b);
}

fn fill<T>(slot: &mut Option<T>, v: T) {
    if slot.is_none() {
        *slot = Some(v);
    }
}

// ---------------------------------------------------------------------------------------
// Front controller, comment template.

fn wire_frontend(b: &mut AppBuilder) {
    let f = rf_frontend::slots_mut(b);
    fill(&mut f.set_rest_request, Arc::new(crate::bootstrap::set_rest_request));
    fill(&mut f.sync_query_flags, Arc::new(crate::glue::sync_query_flags));
    fill(&mut f.error_response, Arc::new(crate::dispatch::error_response));
    // wp-trackback.php: `wp( array( 'tb' => '1' ) )` when it was requested directly.
    b.registry::<rf_login::bridges::LoginBridges>().main_query_post_id =
        Some(Arc::new(rf_frontend::controller::trackback_main_query_post_id));
}

// ---------------------------------------------------------------------------------------
// Block library.

fn wire_blocklib(b: &mut AppBuilder) {
    let c = b.registry::<rf_blocklib_content::ContentBlockSlots>();
    fill(&mut c.comment_form, Arc::new(rf_frontend::comments::comment_form));
    fill(
        &mut c.comments_template,
        Arc::new(|ctx: &Ctx| rf_frontend::comments::comments_template(ctx, "/comments.php", false)),
    );
    fill(
        &mut c.get_icon_content,
        Arc::new(|ctx: &Ctx, name: &str| rf_rest_site::icons::get_registered_icon(ctx, name).and_then(|i| i.content)),
    );
    let s = rf_blocklib_site::slots::slots_mut(b);
    fill(&mut s.classic_menu_to_blocks, Arc::new(rf_widgets::nav_menu::classic_menu_to_blocks));
}

// ---------------------------------------------------------------------------------------
// REST controllers of rf-rest-site.

fn wire_rest_site(b: &mut AppBuilder) {
    let n = b.registry::<rf_rest_site::misc::NavigationFallbackSlot>();
    fill(
        &mut n.create_classic_menu_fallback,
        Arc::new(rf_blocklib_site::navigation::WpNavigationFallback::create_classic_menu_fallback),
    );
    let m = b.registry::<rf_rest_site::nav_menu::NavMenusSlot>();
    fill(&mut m.register_nav_menus, Arc::new(rf_widgets::nav_menu::register_nav_menus));
    fill(&mut m.unregister_nav_menu, Arc::new(rf_widgets::nav_menu::unregister_nav_menu));
    fill(&mut m.get_registered_nav_menus, Arc::new(registered_nav_menus));
    let w = b.registry::<rf_rest_site::widgets::WidgetsSlot>();
    if w.backend.is_none() {
        w.backend = Some(Arc::new(WidgetsRuntime));
    }
    let h = b.registry::<rf_rest_site::site_health::SiteHealthSlot>();
    if h.backend.is_none() {
        h.backend = Some(Arc::new(SiteHealth));
    }
}

/// `get_registered_nav_menus()` (rf-widgets) as `location => description` strings.
pub fn registered_nav_menus(ctx: &Ctx) -> IndexMap<String, String> {
    rf_widgets::nav_menu::get_registered_nav_menus(ctx).into_iter().map(|(k, v)| (k, to_php_string(&v))).collect()
}

/// rf-admin-site's `WP_Site_Health` / `WP_Debug_Data` for the `wp-site-health/v1` routes.
pub struct SiteHealth;

impl rf_rest_site::site_health::SiteHealthBackend for SiteHealth {
    fn test(&self, ctx: &Ctx, test: &str) -> Option<Value> {
        rf_admin_site::site_health::SiteHealthTests.test(ctx, test)
    }
    fn get_sizes(&self, ctx: &Ctx) -> Option<Map<String, Value>> {
        rf_admin_site::site_health::SiteHealthTests.get_sizes(ctx)
    }
}

/// The classic widgets runtime of rf-widgets behind rf-rest-site's widget controllers.
pub struct WidgetsRuntime;

fn widget_list(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

impl rf_rest_site::widgets::WidgetsBackend for WidgetsRuntime {
    fn retrieve_widgets(&self, ctx: &Ctx) {
        rf_widgets::api::retrieve_widgets(ctx, &Value::Bool(false));
    }

    fn get_sidebars_widgets(&self, ctx: &Ctx) -> IndexMap<String, Vec<String>> {
        match rf_widgets::api::wp_get_sidebars_widgets(ctx) {
            Value::Object(m) => m.into_iter().filter(|(k, _)| k != "array_version").map(|(k, v)| (k, widget_list(&v))).collect(),
            _ => IndexMap::new(),
        }
    }

    fn set_sidebars_widgets(&self, ctx: &Ctx, sidebars: IndexMap<String, Vec<String>>) {
        let m: Map<String, Value> = sidebars.into_iter().map(|(k, v)| (k, json!(v))).collect();
        rf_widgets::api::wp_set_sidebars_widgets(ctx, Value::Object(m));
    }

    fn registered_sidebars(&self, ctx: &Ctx) -> IndexMap<String, Map<String, Value>> {
        rf_widgets::api::registered_sidebars(ctx).into_iter().collect()
    }

    fn registered_widgets(&self, ctx: &Ctx) -> IndexMap<String, Map<String, Value>> {
        rf_widgets::api::registered_widgets(ctx)
            .into_iter()
            .map(|(id, w)| {
                let mut data = w.data;
                data.shift_remove("callback");
                if let Some(c) = data.get_mut("classname")
                    && !c.is_string()
                {
                    *c = Value::String(to_php_string(c));
                }
                (id, data)
            })
            .collect()
    }

    fn widget_object(&self, ctx: &Ctx, id_base: &str) -> Option<rf_rest_site::widgets::WidgetObject> {
        let w = rf_widgets::widget::get_widget_object(ctx, id_base)?;
        Some(rf_rest_site::widgets::WidgetObject {
            id_base: w.id_base.clone(),
            name: w.name.clone(),
            class: rf_widgets::widget::get_widget_key(ctx, id_base),
            option_name: w.option_name.clone(),
            widget_options: w.widget_options.clone(),
        })
    }

    fn has_update_callback(&self, ctx: &Ctx, id_base: &str) -> bool {
        rf_widgets::api::registered_widget_update(ctx, id_base).is_some()
    }

    fn get_settings(&self, ctx: &Ctx, id_base: &str) -> Map<String, Value> {
        rf_widgets::widget::get_widget_object(ctx, id_base).map(|w| w.get_settings(ctx)).unwrap_or_default()
    }

    fn call_update_callback(&self, ctx: &Ctx, id_base: &str, post: &Map<String, Value>) {
        rf_widgets::api::call_widget_update(ctx, id_base, &Value::Object(post.clone()));
    }

    fn register_one(&self, ctx: &Ctx, id_base: &str, number: i64) {
        if let Some(w) = rf_widgets::widget::get_widget_object(ctx, id_base) {
            w._set(json!(number));
            rf_widgets::widget::_register_one(ctx, &w, json!(number));
            w.set_updated(false);
        }
    }

    fn reset_updated(&self, ctx: &Ctx, id_base: &str) {
        if let Some(w) = rf_widgets::widget::get_widget_object(ctx, id_base) {
            w.set_updated(false);
        }
    }

    fn update_instance(&self, ctx: &Ctx, id_base: &str, number: i64, new: &Value, old: &Value) -> Value {
        let Some(w) = rf_widgets::widget::get_widget_object(ctx, id_base) else { return Value::Bool(false) };
        w._set(json!(number));
        let instance = w.imp.update(ctx, &w, new, old);
        apply_filters(ctx, "widget_update_callback", instance, &[new.clone(), old.clone(), w.to_value()])
    }

    fn widget_form(&self, ctx: &Ctx, id_base: &str, number: i64, instance: &Value) -> String {
        let Some(w) = rf_widgets::widget::get_widget_object(ctx, id_base) else { return String::new() };
        w._set(json!(number));
        ctx.capture(|| {
            let instance = apply_filters(ctx, "widget_form_callback", instance.clone(), &[w.to_value()]);
            if instance != Value::Bool(false) {
                let ret = w.imp.form(ctx, &w, &instance);
                do_action(ctx, "in_widget_form", &[w.to_value(), ret, instance]);
            }
        })
    }

    fn widget_preview(&self, ctx: &Ctx, id_base: &str, instance: &Value) -> String {
        let key = rf_widgets::widget::get_widget_key(ctx, id_base);
        ctx.capture(|| rf_widgets::api::the_widget(ctx, &key, instance, &json!([])))
    }

    fn render_widget(&self, ctx: &Ctx, widget_id: &str, sidebar_id: &str) -> String {
        rf_widgets::api::wp_render_widget(ctx, widget_id, Some(sidebar_id))
    }

    fn render_widget_control(&self, ctx: &Ctx, widget_id: &str) -> Option<String> {
        rf_widgets::api::wp_render_widget_control(ctx, widget_id)
    }

    fn legacy_widget_preview_iframe(&self, ctx: &Ctx, id_base: &str, instance: &Value) -> String {
        ctx.define("IFRAME_REQUEST", json!(true));
        let head = ctx.capture(|| do_action(ctx, "wp_head", &[]));
        let footer = ctx.capture(|| do_action(ctx, "wp_footer", &[]));
        let instance_v = instance.get("raw").cloned().unwrap_or_else(|| instance.clone());
        let body = self.widget_preview(ctx, id_base, &instance_v);
        format!(
            "\t\t<!doctype html>\n\t\t<html {}>\n\t\t<head>\n\t\t\t<meta charset=\"{}\" />\n\t\t\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />\n\t\t\t<link rel=\"profile\" href=\"https://gmpg.org/xfn/11\" />\n\t\t\t{head}\t\t\t<style>\n\t\t\t\t/* Reset theme styles */\n\t\t\t\thtml, body, #page, #content {{\n\t\t\t\t\tpadding: 0 !important;\n\t\t\t\t\tmargin: 0 !important;\n\t\t\t\t}}\n\t\t\t</style>\n\t\t</head>\n\t\t<body class=\"{}\">\n\t\t<div id=\"page\" class=\"site\">\n\t\t\t<div id=\"content\" class=\"site-content\">\n\t\t\t\t{body}\t\t\t</div><!-- #content -->\n\t\t</div><!-- #page -->\n\t\t{footer}\t\t</body>\n\t\t</html>\n\t\t",
            rf_core::bloginfo::get_language_attributes(ctx, "html"),
            rf_core::bloginfo::get_bloginfo(ctx, "charset", "display"),
            rf_query::post_template::get_body_class(ctx, &Value::Null).join(" "),
        )
    }
}

// ---------------------------------------------------------------------------------------
// Widgets.

fn wire_widgets(b: &mut AppBuilder) {
    let w = rf_widgets::slots::slots_mut(b);
    fill(&mut w.wp_enqueue_editor, Arc::new(rf_admin_content::block_editor::wp_enqueue_editor));
    fill(&mut w.wp_enqueue_code_editor, Arc::new(rf_admin_site::code_editor::wp_enqueue_code_editor));
}

// ---------------------------------------------------------------------------------------
// Admin screens.

fn wire_admin(b: &mut AppBuilder) {
    let c = b.registry::<rf_admin_content::slots::ContentSlots>();
    fill(&mut c.setup_nav_menu_item, Arc::new(rf_widgets::nav_menu::wp_setup_nav_menu_item));
    fill(
        &mut c.rss_output,
        Arc::new(|ctx: &Ctx, url: &str, args: &Value| {
            // wp_widget_rss_output( $rss, $args ): `fetch_feed( $rss )` for a URL.
            let rss = rf_widgets::slots::fetch_feed(ctx, url);
            rf_widgets::widgets::rss::wp_widget_rss_output(ctx, &rss, args);
        }),
    );
    let n = b.registry::<rf_admin_site::customize::CustomizeNavMenusSlot>();
    fill(&mut n.registered_nav_menus, Arc::new(registered_nav_menus));
    // REST `permalink_template` / `generated_slug`: wp-admin/includes/post.php's
    // `get_sample_permalink( $post->ID, $post->post_title, '' )`.
    let r = b.registry::<rf_rest::bridges::RestBridges>();
    fill(
        &mut r.sample_permalink,
        Arc::new(|ctx: &Ctx, post: &rf_models::Post| {
            rf_admin_content::post_screen::get_sample_permalink(ctx, post.id, Some(&post.post_title), Some(""))
                .unwrap_or_else(|_| rf_rest::controllers::posts::sample_permalink_fallback(ctx, post))
        }),
    );
}

// ---------------------------------------------------------------------------------------
// default-filters.php leftovers.

/// default-filters.php: `_delete_option_fresh_site` on `publish_post`, `publish_page`,
/// `wp_ajax_save-widget`, `wp_ajax_widgets-order`, `customize_save_after` (priority 0;
/// rf-rest-site adds the REST widget ones).
fn wire_default_filters(b: &mut AppBuilder) {
    for tag in ["publish_post", "publish_page", "wp_ajax_save-widget", "wp_ajax_widgets-order", "customize_save_after"] {
        b.hooks.add_action(tag, "_delete_option_fresh_site", 0, |ctx, _| delete_option_fresh_site(ctx));
    }
    use crate::bootstrap::schedule_if_missing;
    // default-filters.php (in this order), then update.php's `init` callback.
    b.hooks.add_action("init", "wp_schedule_delete_old_privacy_export_files", 10, |ctx, _| {
        schedule_if_missing(ctx, "wp_privacy_delete_old_export_files", "hourly")
    });
    b.hooks.add_action("init", "wp_schedule_personal_data_cleanup_requests", 10, |ctx, _| {
        schedule_if_missing(ctx, "wp_privacy_personal_data_cleanup_requests", "daily")
    });
    b.hooks.add_action("init", "wp_schedule_update_checks", 10, |ctx, _| {
        for hook in ["wp_version_check", "wp_update_plugins", "wp_update_themes"] {
            schedule_if_missing(ctx, hook, "twicedaily");
        }
    });
    // `wp_schedule_update_user_counts()` (is_main_site() on a single site) and
    // `_wp_check_for_scheduled_update_comment_type()`.
    b.hooks.add_action("admin_init", "wp_schedule_update_user_counts", 10, |ctx, _| {
        schedule_if_missing(ctx, "wp_update_user_counts", "twicedaily")
    });
    b.hooks.add_action("admin_init", "_wp_check_for_scheduled_update_comment_type", 10, |ctx, _| {
        let finished = rf_core::options::get_option_bool(ctx, "finished_updating_comment_type");
        if !finished && matches!(rf_core::cron::wp_next_scheduled(ctx, "wp_update_comment_type_batch", &json!([])), Ok(None)) {
            let _ = rf_core::cron::wp_schedule_single_event(ctx, &json!(ctx.time() + 60), "wp_update_comment_type_batch", &json!([]), false);
        }
    });
}

/// `_delete_option_fresh_site()`: `update_option( 'fresh_site', '0', false )`.
pub fn delete_option_fresh_site(ctx: &Ctx) {
    let _ = rf_core::options::update_option(ctx, "fresh_site", json!("0"), Some(false));
}
