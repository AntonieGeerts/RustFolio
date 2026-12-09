//! `wp-admin/admin.php` — the bootstrap every admin screen runs before its own code —
//! and `set_screen_options()` (misc.php).
//!
//! The integrator's per-request bootstrap (wp-settings.php: `plugins_loaded` … `init` …
//! `wp_loaded`) has already run when a route handler is called; [`admin_bootstrap`] is the
//! rest of `admin.php`: `nocache_headers()`, the db-upgrade redirect, `auth_redirect()`,
//! `set_screen_options()`, `$plugin_page`/`$typenow`/`$taxnow`, `menu.php`, `admin_init`,
//! `$page_hook`/`$hook_suffix`, `set_current_screen()`, plugin pages (`admin.php?page=`),
//! importers (`admin.php?import=`), `load-{$pagenow}` and `admin_action_{$action}`.

use crate::state::with_state;
use crate::util::*;
use rf_core::hooks::{apply_filters_bool, do_action};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Response, RfError, RfResult, Value, json};

/// The finished response for a screen: everything echoed so far (including what rf-assets
/// buffered), with the pending status/headers merged by the dispatcher.
pub fn finish(ctx: &Ctx) -> Response {
    crate::header::flush_assets(ctx);
    Response::html(ctx.take_output())
}

/// `exit;` after output: halt with what was echoed.
pub fn exit_with_output(ctx: &Ctx) -> RfError {
    RfError::Halt(Box::new(finish(ctx)))
}

/// `wp_redirect( $url ); exit;`.
pub fn redirect_exit(ctx: &Ctx, url: &str) -> RfError {
    match rf_auth::redirect::wp_redirect(ctx, url, 302) {
        Ok(_) => rf_auth::redirect::exit(),
        Err(e) => e,
    }
}

/// `wp_safe_redirect( $url ); exit;`.
pub fn safe_redirect_exit(ctx: &Ctx, url: &str) -> RfError {
    match rf_auth::redirect::wp_safe_redirect(ctx, url, 302) {
        Ok(_) => rf_auth::redirect::exit(),
        Err(e) => e,
    }
}

/// `wp_die( $message )` with default title/args.
pub fn die(ctx: &Ctx, message: &str) -> RfError {
    rf_auth::die::wp_die(ctx, message, "", rf_auth::die::DieArgs::default())
}

/// `wp_die( $message, '', 403 )`-style helper.
pub fn die_status(ctx: &Ctx, message: &str, status: u16) -> RfError {
    rf_auth::die::wp_die(ctx, message, "", status)
}

/// `wp_die( '<h1>' . $title . '</h1><p>' . $message . '</p>', 403 )` (the cheatin' pattern).
pub fn die_cheatin(ctx: &Ctx, message: &str) -> RfError {
    let m = format!("<h1>{}</h1>\n<p>{message}</p>", __(ctx, "You need a higher level of permission."));
    rf_auth::die::wp_die(ctx, m.as_str(), "", 403u16)
}

/// `check_admin_referer( $action, $query_arg )` as `?`-able.
pub fn check_admin_referer(ctx: &Ctx, action: &str, query_arg: &str) -> RfResult<()> {
    rf_auth::check_admin_referer(ctx, action, query_arg).map(|_| ())
}

/// The `$plugin_page` / `$page_hook` state of `admin.php`.
#[derive(Default, Clone)]
pub struct AdminRequest {
    /// Set once [`admin_bootstrap`] ran.
    pub booted: bool,
    pub page_hook: Option<String>,
}

/// `wp-admin/admin.php`. Returns `Err(Halt)` when the request ends inside it (redirects,
/// `wp_die()`, plugin pages and importers, which render completely here).
pub fn admin_bootstrap(ctx: &Ctx) -> RfResult<()> {
    if ctx.st::<AdminRequest>().borrow().booted {
        return Ok(());
    }
    ctx.st::<AdminRequest>().borrow_mut().booted = true;
    {
        let mut env = ctx.env_mut();
        env.is_admin = true;
    }
    rf_auth::redirect::nocache_headers(ctx);
    if rf_core::php::truthy(&opt_value(ctx, "db_upgraded")) {
        flush_rewrite_rules(ctx, true);
        rf_core::options::update_option(ctx, "db_upgraded", Value::Bool(false), Some(true))?;
        do_action(ctx, "after_db_upgrade", &[]);
    } else if !ctx.env().doing_ajax
        && !ctx.req.is_post()
        && rf_core::php::value_intval(&opt_value(ctx, "db_version")) != rf_core::WP_DB_VERSION as i64
    {
        let url = admin_url(ctx, &format!("upgrade.php?_wp_http_referer={}", rf_core::util::urlencode(&ctx.request_uri())));
        return Err(redirect_exit(ctx, &url));
    }
    rf_auth::authenticate::auth_redirect(ctx)?;
    // Schedule Trash collection and transient cleanup.
    for hook in ["wp_scheduled_delete", "delete_expired_transients"] {
        if !ctx.installing() && matches!(rf_core::cron::wp_next_scheduled(ctx, hook, &json!([])), Ok(None)) {
            rf_core::cron::wp_schedule_event(ctx, &json!(ctx.time()), "daily", hook, &json!([]), false)?;
        }
    }
    set_screen_options(ctx)?;
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "common");

    let plugin_page = get(ctx, "page").map(|p| crate::menu::plugin_basename(ctx, &p));
    let typenow = req(ctx, "post_type").filter(|t| rf_models::post_types::post_type_exists(ctx, t)).unwrap_or_default();
    let taxnow = req(ctx, "taxonomy").filter(|t| rf_models::taxonomies::taxonomy_exists(ctx, t)).unwrap_or_default();
    {
        let mut env = ctx.env_mut();
        env.typenow = typenow.clone();
        env.taxnow = taxnow.clone();
    }
    with_state(ctx, |s| s.plugin_page = plugin_page.clone());
    crate::menu::build_admin_menu(ctx)?;
    do_action(ctx, "admin_init", &[]);
    ctx.check_exit()?;

    let pagenow = crate::state::pagenow(ctx);
    let mut page_hook: Option<String> = None;
    if let Some(pp) = &plugin_page {
        let the_parent = if typenow.is_empty() { pagenow.clone() } else { format!("{pagenow}?post_type={typenow}") };
        page_hook = crate::menu::get_plugin_page_hook(ctx, pp, &the_parent);
        if page_hook.is_none() {
            page_hook = crate::menu::get_plugin_page_hook(ctx, pp, pp);
            if page_hook.is_none() && pagenow == "edit.php" && crate::menu::get_plugin_page_hook(ctx, pp, "tools.php").is_some() {
                let qs = ctx.request_uri().split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
                let qs = if qs.is_empty() { format!("page={pp}") } else { qs };
                return Err(redirect_exit(ctx, &admin_url(ctx, &format!("tools.php?{qs}"))));
            }
        }
    }
    let hook_suffix = page_hook.clone().or_else(|| plugin_page.clone()).unwrap_or_else(|| pagenow.clone());
    ctx.env_mut().hook_suffix = hook_suffix.clone();
    with_state(ctx, |s| s.page_hook = page_hook.clone());
    ctx.st::<AdminRequest>().borrow_mut().page_hook = page_hook.clone();
    crate::screen::set_current_screen(ctx, "")?;

    if let Some(pp) = &plugin_page {
        if let Some(ph) = &page_hook {
            do_action(ctx, &format!("load-{ph}"), &[]);
            ctx.check_exit()?;
            if !get_isset(ctx, "noheader") {
                crate::header::admin_header(ctx)?;
            }
            crate::header::print_action(ctx, ph, &[]);
            ctx.check_exit()?;
        } else {
            if validate_file(pp, &[]) != 0 {
                return Err(die(ctx, &__(ctx, "Invalid plugin page.")));
            }
            let Some(cb) = crate::plugins::plugin_file_page(ctx, pp) else {
                return Err(die(ctx, &sprintf(&__(ctx, "Cannot load %s."), &[&htmlentities(pp)])));
            };
            do_action(ctx, &format!("load-{pp}"), &[]);
            ctx.check_exit()?;
            if !get_isset(ctx, "noheader") {
                crate::header::admin_header(ctx)?;
            }
            cb(ctx);
            ctx.check_exit()?;
        }
        crate::header::admin_footer(ctx);
        return Err(exit_with_output(ctx));
    } else if let Some(importer) = get(ctx, "import") {
        if !can(ctx, "import") {
            return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to import content into this site.")));
        }
        let invalid = || admin_url(ctx, &format!("import.php?invalid={importer}"));
        if validate_file(&importer, &[]) != 0 {
            return Err(redirect_exit(ctx, &invalid()));
        }
        let cb = crate::state::read_state(ctx, |s| s.importers.get(&importer).map(|i| i.callback.clone()));
        let Some(cb) = cb else {
            return Err(redirect_exit(ctx, &invalid()));
        };
        do_action(ctx, &format!("load-importer-{importer}"), &[]);
        ctx.check_exit()?;
        with_state(ctx, |s| {
            s.title = Some(__(ctx, "Import"));
            s.parent_file = Some("tools.php".into());
            s.submenu_file = Some("import.php".into());
        });
        if !get_isset(ctx, "noheader") {
            crate::header::admin_header(ctx)?;
        }
        if apply_filters_bool(ctx, "force_filtered_html_on_import", false, &[]) {
            rf_formatting::kses::kses_init_filters(ctx);
        }
        cb(ctx);
        ctx.check_exit()?;
        crate::header::admin_footer(ctx);
        flush_rewrite_rules(ctx, false);
        return Err(exit_with_output(ctx));
    } else {
        do_action(ctx, &format!("load-{pagenow}"), &[]);
        ctx.check_exit()?;
        if typenow == "page" {
            if pagenow == "post-new.php" {
                do_action(ctx, "load-page-new.php", &[]);
            } else if pagenow == "post.php" {
                do_action(ctx, "load-page.php", &[]);
            }
        } else if pagenow == "edit-tags.php" {
            if taxnow == "category" {
                do_action(ctx, "load-categories.php", &[]);
            } else if taxnow == "link_category" {
                do_action(ctx, "load-edit-link-categories.php", &[]);
            }
        } else if pagenow == "term.php" {
            do_action(ctx, "load-edit-tags.php", &[]);
        }
        ctx.check_exit()?;
    }
    if let Some(action) = req(ctx, "action").filter(|a| !a.is_empty()) {
        do_action(ctx, &format!("admin_action_{action}"), &[]);
        ctx.check_exit()?;
    }
    Ok(())
}

/// PHP `htmlentities()` for ASCII-ish input (`&`, `<`, `>`, `"`).
pub fn htmlentities(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// `flush_rewrite_rules( $hard )` through [`crate::slots::AdminSlots::flush_rewrite_rules`];
/// fallback deletes the `rewrite_rules` option (regenerated lazily).
pub fn flush_rewrite_rules(ctx: &Ctx, hard: bool) {
    if let Some(f) = crate::slots::slots(ctx).flush_rewrite_rules {
        f(ctx, hard);
    } else {
        let _ = rf_core::options::update_option(ctx, "rewrite_rules", json!(""), None);
    }
}

/// `set_screen_options()`.
pub fn set_screen_options(ctx: &Ctx) -> RfResult<()> {
    let Some(Value::Object(so)) = ctx.req.post.get("wp_screen_options").cloned() else {
        return Ok(());
    };
    check_admin_referer(ctx, "screen-options-nonce", "screenoptionnonce")?;
    let uid = current_user_id(ctx);
    if uid == 0 {
        return Ok(());
    }
    let mut option = so.get("option").map(to_php_string).unwrap_or_default();
    let raw_value = so.get("value").cloned().unwrap_or(Value::Null);
    if sanitize_key(ctx, &option) != option {
        return Ok(());
    }
    let mut map_option = option.clone();
    let ty = map_option.replace("edit_", "").replace("_per_page", "");
    let taxes = rf_models::taxonomies::get_taxonomies(ctx, &json!({}), "and");
    let pts = rf_models::post_types::get_post_types(ctx, &json!({}), "and");
    if taxes.contains(&ty) {
        map_option = "edit_tags_per_page".into();
    } else if pts.contains(&ty) {
        map_option = "edit_per_page".into();
    } else {
        option = option.replace('-', "_");
    }
    let value: Value = match map_option.as_str() {
        "edit_per_page" | "users_per_page" | "edit_comments_per_page" | "upload_per_page" | "edit_tags_per_page" | "plugins_per_page"
        | "export_personal_data_requests_per_page" | "remove_personal_data_requests_per_page" | "sites_network_per_page"
        | "users_network_per_page" | "site_users_network_per_page" | "plugins_network_per_page" | "themes_network_per_page"
        | "site_themes_network_per_page" => {
            let v = rf_core::php::value_intval(&raw_value);
            if !(1..=999).contains(&v) {
                return Ok(());
            }
            json!(v)
        }
        _ => {
            let mut screen_option = Value::Bool(false);
            if option.ends_with("_page") || option == "layout_columns" {
                screen_option = rf_core::hooks::apply_filters(ctx, "set-screen-option", screen_option, &[json!(option), raw_value.clone()]);
            }
            let v = rf_core::hooks::apply_filters(ctx, &format!("set_screen_option_{option}"), screen_option, &[json!(option), raw_value.clone()]);
            if v == Value::Bool(false) {
                return Ok(());
            }
            v
        }
    };
    rf_models::users::update_user_meta(ctx, uid, &option, value)?;
    let referer = rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default();
    let mut url = rf_core::util::remove_query_arg(&["pagenum", "apage", "paged"], &referer);
    if let Some(mode) = post(ctx, "mode") {
        url = rf_core::util::add_query_arg(&[("mode", Some(&mode))], &url);
    }
    Err(safe_redirect_exit(ctx, &url))
}

/// Run a screen: `admin.php`, then `body` (which echoes the screen, typically
/// `admin_header` … `admin_footer`), and return the finished response.
pub fn run_screen(ctx: &Ctx, body: impl FnOnce(&Ctx) -> RfResult<()>) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    body(ctx)?;
    Ok(finish(ctx))
}
