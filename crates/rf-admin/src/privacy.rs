//! Privacy settings: `wp-admin/options-privacy.php`, `wp-admin/privacy-policy-guide.php`
//! and `WP_Privacy_Policy_Content` (wp-admin/includes/class-wp-privacy-policy-content.php):
//! `wp_add_privacy_policy_content()`, `add_suggested_content` (`admin_init`, 1),
//! `text_change_check` (`admin_init`, 100), `get_suggested_policy_text()`,
//! `privacy_policy_guide()`, `_policy_page_updated` (`post_updated`).

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::screen::{HelpTab, get_current_screen};
use crate::template::{NoticeArgs, add_settings_error, get_submit_button_attrs, wp_admin_notice, wp_get_admin_notice};
use crate::util::*;
use rf_core::hooks::Hooks;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Response, RfResult, Value, json};

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// `WP_Privacy_Policy_Content::$policy_content` (per request).
#[derive(Default)]
pub struct PolicyContent {
    pub items: Vec<(String, String)>,
}

/// `WP_Privacy_Policy_Content::add( $plugin_name, $policy_text )`.
pub fn policy_content_add(ctx: &Ctx, plugin_name: &str, policy_text: &str) {
    if plugin_name.is_empty() || policy_text.is_empty() {
        return;
    }
    let st = ctx.st::<PolicyContent>();
    let mut st = st.borrow_mut();
    let item = (plugin_name.to_string(), policy_text.to_string());
    if !st.items.contains(&item) {
        st.items.push(item);
    }
}

/// `wp_add_privacy_policy_content( $plugin_name, $policy_text )` (plugin.php): only from
/// `admin_init` (or before it) in the admin.
pub fn wp_add_privacy_policy_content(ctx: &Ctx, plugin_name: &str, policy_text: &str) {
    if !ctx.is_admin() {
        return;
    }
    if !rf_core::hooks::doing_filter(ctx, Some("admin_init")) && rf_core::hooks::did_action(ctx, "admin_init") > 0 {
        return;
    }
    policy_content_add(ctx, plugin_name, policy_text);
}

/// `WP_Privacy_Policy_Content::add_suggested_content()`.
pub fn add_suggested_content(ctx: &Ctx) {
    let content = rf_schema::privacy::get_default_content(ctx, false, false);
    wp_add_privacy_policy_content(ctx, &__(ctx, "WordPress"), &content);
}

fn policy_page_id(ctx: &Ctx) -> u64 {
    value_intval(&opt_value(ctx, "wp_page_for_privacy_policy")).max(0) as u64
}

fn suggested_meta(ctx: &Ctx, page: u64) -> Vec<Value> {
    match rf_models::meta::get_post_meta(ctx, page, "_wp_suggested_privacy_policy_content", false) {
        Ok(Value::Array(a)) => a,
        _ => Vec::new(),
    }
}

fn field(v: &Value, k: &str) -> String {
    v.get(k).map(to_php_string).unwrap_or_default()
}

/// `WP_Privacy_Policy_Content::text_change_check()`.
pub fn text_change_check(ctx: &Ctx) -> bool {
    let page = policy_page_id(ctx);
    if page == 0 || !can_id(ctx, "edit_post", page) {
        return false;
    }
    let old_raw = suggested_meta(ctx, page);
    if old_raw.is_empty() {
        return false;
    }
    let cached = opt(ctx, "_wp_suggested_policy_text_has_changed");
    if rf_core::hooks::did_action(ctx, "admin_init") == 0 {
        return cached == "changed";
    }
    let mut new: Vec<(String, String)> = ctx.st::<PolicyContent>().borrow().items.clone();
    let mut old: Vec<(String, String)> = old_raw
        .iter()
        .filter(|d| d.is_object() && !d.get("removed").is_some_and(truthy))
        .map(|d| (field(d, "plugin_name"), field(d, "policy_text")))
        .collect();
    old.sort();
    new.sort();
    let state = if new != old {
        rf_core::hooks::add_action(ctx, "admin_notices", "WP_Privacy_Policy_Content::policy_text_changed_notice", 10, |ctx, _| {
            policy_text_changed_notice(ctx)
        });
        "changed"
    } else {
        "not-changed"
    };
    if cached != state {
        let _ = rf_core::options::update_option(ctx, "_wp_suggested_policy_text_has_changed", json!(state), Some(false));
    }
    state == "changed"
}

/// `WP_Privacy_Policy_Content::policy_text_changed_notice()`.
pub fn policy_text_changed_notice(ctx: &Ctx) {
    let id = get_current_screen(ctx).map(|s| s.borrow().id.clone()).unwrap_or_default();
    if id != "privacy" {
        return;
    }
    let msg = sprintf(
        &__(ctx, "The suggested privacy policy text has changed. Please <a href=\"%s\">review the guide</a> and update your privacy policy."),
        &[&esc_url(ctx, &admin_url(ctx, "privacy-policy-guide.php?tab=policyguide"))],
    );
    wp_admin_notice(ctx, &msg, &NoticeArgs { kind: "warning".into(), additional_classes: vec!["policy-text-updated".into()], dismissible: true, ..Default::default() });
}

/// `WP_Privacy_Policy_Content::_policy_page_updated( $post_id )`.
pub fn _policy_page_updated(ctx: &Ctx, post_id: u64) {
    let page = policy_page_id(ctx);
    if page == 0 || page != post_id {
        return;
    }
    let old = suggested_meta(ctx, page);
    let mut done: Vec<Value> = Vec::new();
    let mut update_cache = false;
    for d in old {
        if d.get("removed").is_some_and(truthy) {
            update_cache = true;
            continue;
        }
        if d.get("updated").is_some_and(truthy) {
            done.push(json!({"plugin_name": d["plugin_name"], "policy_text": d["policy_text"], "added": d["updated"]}));
            update_cache = true;
        } else {
            done.push(d);
        }
    }
    if update_cache {
        let _ = rf_models::meta::delete_post_meta(ctx, page, "_wp_suggested_privacy_policy_content", &Value::String(String::new()));
        for d in done {
            let _ = rf_models::meta::add_post_meta(ctx, page, "_wp_suggested_privacy_policy_content", d, false);
        }
    }
}

/// `WP_Privacy_Policy_Content::get_suggested_policy_text()` (updates the cache meta).
pub fn get_suggested_policy_text(ctx: &Ctx) -> Vec<Value> {
    let page = policy_page_id(ctx);
    let mut checked: Vec<Value> = Vec::new();
    let time = ctx.time();
    let mut update_cache = false;
    let mut new: Vec<Option<(String, String)>> = ctx.st::<PolicyContent>().borrow().items.iter().cloned().map(Some).collect();
    let mut old: Vec<Option<Value>> = if page != 0 { suggested_meta(ctx, page).into_iter().map(Some).collect() } else { Vec::new() };
    for new_slot in new.iter_mut() {
        let Some((n_name, n_text)) = new_slot.clone() else { continue };
        for old_slot in old.iter_mut() {
            let Some(mut od) = old_slot.clone() else { continue };
            let mut found = false;
            if field(&od, "policy_text") == n_text {
                if field(&od, "plugin_name") != n_name {
                    od["plugin_name"] = json!(n_name);
                    update_cache = true;
                }
                if od.get("removed").is_some_and(truthy) {
                    if let Value::Object(m) = &mut od {
                        m.shift_remove("removed");
                        m.insert("added".into(), json!(time));
                    }
                    update_cache = true;
                }
                checked.push(od);
                found = true;
            } else if field(&od, "plugin_name") == n_name {
                checked.push(json!({"plugin_name": n_name, "policy_text": n_text, "updated": time}));
                found = true;
                update_cache = true;
            }
            if found {
                *new_slot = None;
                *old_slot = None;
                break;
            }
        }
    }
    let new: Vec<(String, String)> = new.into_iter().flatten().collect();
    if !new.is_empty() {
        for (n, t) in &new {
            if !n.is_empty() && !t.is_empty() {
                checked.push(json!({"plugin_name": n, "policy_text": t, "added": time}));
            }
        }
        update_cache = true;
    }
    let old: Vec<Value> = old.into_iter().flatten().collect();
    if !old.is_empty() {
        for od in &old {
            let (n, t) = (field(od, "plugin_name"), field(od, "policy_text"));
            if !n.is_empty() && !t.is_empty() {
                checked.push(json!({"plugin_name": n, "policy_text": t, "removed": time}));
            }
        }
        update_cache = true;
    }
    if update_cache && page != 0 {
        let _ = rf_models::meta::delete_post_meta(ctx, page, "_wp_suggested_privacy_policy_content", &Value::String(String::new()));
        for d in &checked {
            let _ = rf_models::meta::add_post_meta(ctx, page, "_wp_suggested_privacy_policy_content", d.clone(), false);
        }
    }
    checked
}

/// `WP_Privacy_Policy_Content::privacy_policy_guide()`.
pub fn privacy_policy_guide(ctx: &Ctx) {
    let content = get_suggested_policy_text(ctx);
    let date_format = __(ctx, "F j, Y");
    for (i, section) in content.iter().enumerate() {
        let i = i + 1;
        let mut removed = String::new();
        let (mut badge_class, mut badge_title) = (String::new(), String::new());
        let is_removed = section.get("removed").is_some_and(truthy);
        let is_updated = section.get("updated").is_some_and(truthy);
        if is_removed {
            badge_class = " red".into();
            let date = rf_l10n::date::date_i18n(ctx, &date_format, Some(value_intval(&section["removed"])), false);
            badge_title = sprintf(&__(ctx, "Removed %s."), &[&date]);
            let msg = sprintf(&__(ctx, "You deactivated this plugin on %s and may no longer need this policy."), &[&date]);
            removed = wp_get_admin_notice(ctx, &msg, &NoticeArgs { kind: "info".into(), additional_classes: vec!["inline".into()], ..Default::default() });
        } else if is_updated {
            badge_class = " blue".into();
            let date = rf_l10n::date::date_i18n(ctx, &date_format, Some(value_intval(&section["updated"])), false);
            badge_title = sprintf(&__(ctx, "Updated %s."), &[&date]);
        }
        let plugin_name = esc_html(ctx, &field(section, "plugin_name"));
        e(ctx, &format!(
            "\t\t\t<h4 class=\"privacy-settings-accordion-heading\">\n\t\t\t\t<button aria-expanded=\"false\" class=\"privacy-settings-accordion-trigger\" aria-controls=\"privacy-settings-accordion-block-{i}\" type=\"button\">\n\t\t\t\t<span class=\"title\">{plugin_name}</span>\n\t\t\t\t"
        ));
        if is_removed || is_updated {
            e(ctx, &format!("\t\t\t\t<span class=\"badge {badge_class}\"> {badge_title}</span>\n\t\t\t\t"));
        }
        e(ctx, &format!(
            "\t\t\t\t<span class=\"icon\"></span>\n\t\t\t</button>\n\t\t\t</h4>\n\t\t\t<div id=\"privacy-settings-accordion-block-{i}\" class=\"privacy-settings-accordion-panel privacy-text-box-body\" hidden=\"hidden\">\n\t\t\t\t<div class=\"privacy-text-copy-content\">\n\t\t\t\t\t{removed}{}\t\t\t\t</div>\n\t\t\t\t",
            field(section, "policy_text")
        ));
        if !is_removed {
            e(ctx, &format!(
                "\t\t\t\t<div class=\"privacy-settings-accordion-actions\">\n\t\t\t\t\t<span class=\"success\" aria-hidden=\"true\">{}</span>\n\t\t\t\t\t<button type=\"button\" class=\"privacy-text-copy button\">\n\t\t\t\t\t\t<span aria-hidden=\"true\">{}</span>\n\t\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t\t\t{}\t\t\t\t\t\t</span>\n\t\t\t\t\t</button>\n\t\t\t\t</div>\n\t\t\t\t",
                __(ctx, "Copied!"),
                __(ctx, "Copy suggested policy text to clipboard"),
                sprintf(&__(ctx, "Copy suggested policy text from %s."), &[&plugin_name])
            ));
        }
        e(ctx, "\t\t\t</div>\n\t\t\t");
    }
}

/// Hooks: `admin_init` → `add_suggested_content` (1) / `text_change_check` (100),
/// `post_updated` → `_policy_page_updated`.
pub fn register_hooks(h: &mut Hooks) {
    h.add_action("admin_init", "WP_Privacy_Policy_Content::add_suggested_content", 1, |ctx, _| add_suggested_content(ctx));
    h.add_action("admin_init", "WP_Privacy_Policy_Content::text_change_check", 100, |ctx, _| {
        text_change_check(ctx);
    });
    h.add_action("post_updated", "WP_Privacy_Policy_Content::_policy_page_updated", 10, |ctx, a| {
        _policy_page_updated(ctx, a.first().map(value_intval).unwrap_or(0).max(0) as u64)
    });
}

fn privacy_header(ctx: &Ctx, guide: bool) {
    e(ctx, &format!(
        "<div class=\"privacy-settings-header\">\n\t<div class=\"privacy-settings-title-section\">\n\t\t<h1>\n\t\t\t{}\t\t</h1>\n\t</div>\n\n\t<nav class=\"privacy-settings-tabs-wrapper hide-if-no-js\" aria-label=\"{}\">\n\t\t<a href=\"{}\" class=\"privacy-settings-tab{}\">\n\t\t\t{}\t\t</a>\n\n\t\t<a href=\"{}\" class=\"privacy-settings-tab{}\">\n\t\t\t{}\t\t</a>\n\t</nav>\n</div>\n\n<hr class=\"wp-header-end\">\n\n",
        __(ctx, "Privacy"),
        esc_attr__(ctx, "Secondary menu"),
        esc_url(ctx, &admin_url(ctx, "options-privacy.php")),
        if guide { "" } else { " active\" aria-current=\"true" },
        _x(ctx, "Settings", "Privacy Settings"),
        esc_url(ctx, &admin_url(ctx, "options-privacy.php?tab=policyguide")),
        if guide { " active\" aria-current=\"true" } else { "" },
        _x(ctx, "Policy Guide", "Privacy Settings"),
    ));
    wp_admin_notice(ctx, &__(ctx, "The Privacy Settings require JavaScript."), &NoticeArgs { kind: "error".into(), additional_classes: vec!["hide-if-js".into()], ..Default::default() });
}

fn privacy_body_class(ctx: &Ctx) {
    rf_core::hooks::add_filter(ctx, "admin_body_class", "privacy-settings-body-class", 10, |_ctx, v, _| {
        Value::String(format!("{} privacy-settings ", to_php_string(&v)))
    });
}

/// `wp-admin/privacy-policy-guide.php` (also `options-privacy.php?tab=policyguide`).
pub fn privacy_policy_guide_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "manage_privacy_options") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to manage privacy options on this site.")));
    }
    render_policy_guide(ctx)
}

fn render_policy_guide(ctx: &Ctx) -> RfResult<Response> {
    crate::state::set_title(ctx, &__(ctx, "Privacy Policy Guide"));
    privacy_body_class(ctx);
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "privacy-tools");
    admin_header(ctx)?;
    privacy_header(ctx, true);
    e(ctx, &format!(
        "\n<div class=\"privacy-settings-body hide-if-no-js\">\n\t<h2>{}</h2>\n\t<h3 class=\"section-title\">{}</h3>\n\t<p>{}</p>\n\t<p>{}</p>\n\t<p>{}</p>\n\t<p>{}</p>\n\t<div class=\"privacy-settings-accordion\">\n\t\t<h4 class=\"privacy-settings-accordion-heading\">\n\t\t\t<button aria-expanded=\"false\" class=\"privacy-settings-accordion-trigger\" aria-controls=\"privacy-settings-accordion-block-privacy-policy-guide\" type=\"button\">\n\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t<span class=\"icon\"></span>\n\t\t\t</button>\n\t\t</h4>\n\t\t<div id=\"privacy-settings-accordion-block-privacy-policy-guide\" class=\"privacy-settings-accordion-panel\" hidden=\"hidden\">\n\t\t\t{}\t\t</div>\n\t</div>\n\t<hr class=\"hr-separator\">\n\t<h3 class=\"section-title\">{}</h3>\n\t<div class=\"privacy-settings-accordion wp-privacy-policy-guide\">\n\t\t",
        __(ctx, "Privacy Policy Guide"),
        __(ctx, "Introduction"),
        __(ctx, "This text template will help you to create your website&#8217;s privacy policy."),
        __(ctx, "The template contains a suggestion of sections you most likely will need. Under each section heading, you will find a short summary of what information you should provide, which will help you to get started. Some sections include suggested policy content, others will have to be completed with information from your theme and plugins."),
        __(ctx, "Please edit your privacy policy content, making sure to delete the summaries, and adding any information from your theme and plugins. Once you publish your policy page, remember to add it to your navigation menu."),
        __(ctx, "It is your responsibility to write a comprehensive privacy policy, to make sure it reflects all national and international legal requirements on privacy, and to keep your policy current and accurate."),
        __(ctx, "Privacy Policy Guide"),
        rf_schema::privacy::get_default_content(ctx, true, false),
        __(ctx, "Policies"),
    ));
    privacy_policy_guide(ctx);
    e(ctx, "\t</div>\n</div>\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/options-privacy.php` (settings tab, POST `set-privacy-page` /
/// `create-privacy-page`; `?tab=policyguide` renders the guide).
pub fn options_privacy(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "manage_privacy_options") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to manage privacy options on this site.")));
    }
    if get(ctx, "tab").as_deref() == Some("policyguide") {
        return render_policy_guide(ctx);
    }
    crate::state::set_title(ctx, &__(ctx, "Privacy"));
    privacy_body_class(ctx);
    let action = post(ctx, "action").unwrap_or_default();
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "The Privacy screen lets you either build a new privacy-policy page or choose one you already have to show."),
            __(ctx, "This screen includes suggestions to help you write your own privacy policy. However, it is your responsibility to use these resources correctly, to provide the information required by your privacy policy, and to keep this information current and accurate.")
        )));
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/settings-privacy-screen/\">Documentation on Privacy Settings</a>")
        ));
    }
    if !action.is_empty() && action != "0" {
        check_admin_referer(ctx, &action, "_wpnonce")?;
        if action == "set-privacy-page" {
            let previous = policy_page_id(ctx);
            let new_id = post(ctx, "page_for_privacy_policy").map(|v| value_intval(&json!(v))).unwrap_or(0);
            rf_core::options::update_option(ctx, "wp_page_for_privacy_policy", json!(new_id), None)?;
            let mut kind = "success";
            let msg = if new_id != 0 {
                let status = rf_models::posts::get_post_status(ctx, new_id.max(0) as u64)?.unwrap_or_default();
                if status == "publish" && can(ctx, "edit_theme_options") && rf_themejson::theme_env::current_theme_supports(ctx, "menus") {
                    sprintf(
                        &__(ctx, "Privacy Policy page setting updated successfully. Remember to <a href=\"%s\">update your menus</a>!"),
                        &[&esc_url(ctx, &rf_core::util::add_query_arg(&[("autofocus[panel]", Some("nav_menus"))], &admin_url(ctx, "customize.php")))],
                    )
                } else {
                    __(ctx, "Privacy Policy page updated successfully.")
                }
            } else if previous != 0 {
                __(ctx, "Privacy Policy page removed.")
            } else {
                kind = "info";
                __(ctx, "No Privacy Policy page is currently set.")
            };
            add_settings_error(ctx, "page_for_privacy_policy", "page_for_privacy_policy", &msg, kind);
        } else if action == "create-privacy-page" {
            let content = rf_schema::privacy::get_default_content(ctx, false, true);
            let r = rf_models::posts::insert::wp_insert_post(
                ctx,
                &json!({"post_title": __(ctx, "Privacy Policy"), "post_status": "draft", "post_type": "page", "post_content": content}),
                true,
            )?;
            match r {
                Ok(id) if id > 0 => {
                    rf_core::options::update_option(ctx, "wp_page_for_privacy_policy", json!(id), None)?;
                    return Err(redirect_exit(ctx, &admin_url(ctx, &format!("post.php?post={id}&action=edit"))));
                }
                _ => add_settings_error(ctx, "page_for_privacy_policy", "page_for_privacy_policy", &__(ctx, "Unable to create a Privacy Policy page."), "error"),
            }
        }
    }
    let mut page_exists = false;
    let page_id = policy_page_id(ctx);
    if page_id != 0 {
        match rf_models::posts::get_post(ctx, page_id)? {
            None => add_settings_error(
                ctx,
                "page_for_privacy_policy",
                "page_for_privacy_policy",
                &__(ctx, "The currently selected Privacy Policy page does not exist. Please create or select a new page."),
                "error",
            ),
            Some(p) if p.post_status == "trash" => add_settings_error(
                ctx,
                "page_for_privacy_policy",
                "page_for_privacy_policy",
                &sprintf(
                    &__(ctx, "The currently selected Privacy Policy page is in the Trash. Please create or select a new Privacy Policy page or <a href=\"%s\">restore the current page</a>."),
                    &["edit.php?post_status=trash&post_type=page"],
                ),
                "error",
            ),
            Some(_) => page_exists = true,
        }
    }
    crate::state::set_parent_file(ctx, "options-general.php");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "privacy-tools");
    admin_header(ctx)?;
    privacy_header(ctx, false);
    e(ctx, &format!(
        "\n<div class=\"privacy-settings-body hide-if-no-js\">\n\t<h2>{}</h2>\n\t<p>\n\t\t{}\t\t{}\t</p>\n\t<p>\n\t\t{}\t\t{}\t</p>\n\t<p>\n\t\t{}\t\t{}\t</p>\n\t<p>\n\t\t",
        __(ctx, "Privacy Settings"),
        __(ctx, "As a website owner, you may need to follow national or international privacy laws. For example, you may need to create and display a privacy policy."),
        __(ctx, "If you already have a Privacy Policy page, please select it below. If not, please create one."),
        __(ctx, "The new page will include help and suggestions for your privacy policy."),
        __(ctx, "However, it is your responsibility to use those resources correctly, to provide the information that your privacy policy requires, and to keep that information current and accurate."),
        __(ctx, "After your Privacy Policy page is set, you should edit it."),
        __(ctx, "You should also review your privacy policy from time to time, especially after installing or updating any themes or plugins. There may be changes or new suggested information for you to consider adding to your policy."),
    ));
    if page_exists {
        let edit_href = rf_core::util::add_query_arg(&[("post", Some(&page_id.to_string())), ("action", Some("edit"))], &admin_url(ctx, "post.php"));
        let view_href = crate::links::get_permalink(ctx, page_id);
        e(ctx, "\t\t\t\t<strong>\n\t\t\t\t");
        let status = rf_models::posts::get_post_status(ctx, page_id)?.unwrap_or_default();
        let fmt = if status == "publish" {
            __(ctx, "<a href=\"%1$s\">Edit</a> or <a href=\"%2$s\">view</a> your Privacy Policy page content.")
        } else {
            __(ctx, "<a href=\"%1$s\">Edit</a> or <a href=\"%2$s\">preview</a> your Privacy Policy page content.")
        };
        e(ctx, &sprintf(&fmt, &[&esc_url(ctx, &edit_href), &esc_url(ctx, &view_href)]));
        e(ctx, "\t\t\t\t</strong>\n\t\t\t");
    }
    e(ctx, &sprintf(
        &__(ctx, "Need help putting together your new Privacy Policy page? <a href=\"%1$s\" %2$s>Check out the privacy policy guide%3$s</a> for recommendations on what content to include, along with policies suggested by your plugins and theme."),
        &[&esc_url(ctx, &admin_url(ctx, "options-privacy.php?tab=policyguide")), "", ""],
    ));
    e(ctx, "\t</p>\n\t<hr>\n\t");
    let has_pages = !ctx
        .db()
        .get_col(&format!("SELECT ID FROM {} WHERE post_type = 'page' AND post_status IN ('publish','draft') LIMIT 1", ctx.db().posts()), ())?
        .is_empty();
    e(ctx, &format!(
        "\t<table class=\"form-table tools-privacy-policy-page\" role=\"presentation\">\n\t\t<tr>\n\t\t\t<th scope=\"row\">\n\t\t\t\t<label for=\"create-page\">\n\t\t\t\t{}\t\t\t\t</label>\n\t\t\t</th>\n\t\t\t<td>\n\t\t\t\t<form class=\"wp-create-privacy-page\" method=\"post\">\n\t\t\t\t\t<input type=\"hidden\" name=\"action\" value=\"create-privacy-page\" />\n\t\t\t\t\t",
        if has_pages { __(ctx, "Create a new Privacy Policy page") } else { __(ctx, "There are no pages.") }
    ));
    e(ctx, &crate::util::wp_nonce_field(ctx, "create-privacy-page", "_wpnonce", true));
    e(ctx, &get_submit_button_attrs(ctx, &__(ctx, "Create"), "secondary", "submit", false, &[("id", "create-page")]));
    e(ctx, "\t\t\t\t</form>\n\t\t\t</td>\n\t\t</tr>\n\t\t");
    if has_pages {
        e(ctx, &format!(
            "\t\t<tr>\n\t\t\t<th scope=\"row\">\n\t\t\t\t<label for=\"page_for_privacy_policy\">\n\t\t\t\t\t{}\t\t\t\t</label>\n\t\t\t</th>\n\t\t\t<td>\n\t\t\t\t<form method=\"post\">\n\t\t\t\t\t<input type=\"hidden\" name=\"action\" value=\"set-privacy-page\" />\n\t\t\t\t\t",
            if page_exists { __(ctx, "Change your Privacy Policy page") } else { __(ctx, "Select a Privacy Policy page") }
        ));
        crate::dropdowns::wp_dropdown_pages(
            ctx,
            &json!({"name": "page_for_privacy_policy", "show_option_none": __(ctx, "&mdash; Select &mdash;"), "option_none_value": "0", "selected": page_id, "post_status": ["draft", "publish"]}),
        );
        e(ctx, &crate::util::wp_nonce_field(ctx, "set-privacy-page", "_wpnonce", true));
        e(ctx, &get_submit_button_attrs(ctx, &__(ctx, "Use This Page"), "primary", "submit", false, &[("id", "set-page")]));
        e(ctx, "\t\t\t\t</form>\n\t\t\t</td>\n\t\t</tr>\n\t\t");
    }
    e(ctx, "\t</table>\n</div>\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}
