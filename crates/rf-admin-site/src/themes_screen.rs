//! `wp-admin/themes.php`, `wp_prepare_themes_for_js()`, `get_theme_update_available()`,
//! `delete_theme()` and the theme-browser JS templates.

use crate::plugin_api::{is_php_version_compatible, is_wp_version_compatible, entries_push, entries_unique, php_entries, php_from_entries, wp_get_update_php_annotation, wp_get_update_php_url};
use crate::plugins_screen::{add_thickbox, wp_is_auto_update_enabled_for_type};
use crate::update_api;
use crate::util::*;
use indexmap::IndexMap;
use rf_admin::screen::{HelpTab, get_current_screen};
use rf_admin::template::{NoticeArgs, wp_admin_notice, wp_get_admin_notice};
use rf_core::hooks::{apply_filters, do_action};
use rf_core::options::{get_site_option, update_site_option};
use rf_core::php::truthy;
use rf_core::{Ctx, Map, Response, RfResult, Value, WpError, json};
use rf_theme::theme::WpTheme;
use rf_theme::themes::{GetThemesArgs, wp_get_theme, wp_get_themes};
use std::rc::Rc;

/// Which requirement an incompatibility message is about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Both WordPress and PHP.
    Both,
    /// WordPress only.
    Wp,
    /// PHP only.
    Php,
}

/// `wp_update_php_annotation( $before, $after, $display )` as a string (empty when there is
/// no annotation).
pub fn update_php_annotation(ctx: &Ctx, before: &str, after: &str) -> String {
    let a = wp_get_update_php_annotation(ctx);
    if a.is_empty() { a } else { format!("{before}{a}{after}") }
}

/// The capability-dependent " Please update WordPress … / learn more about updating PHP"
/// suffix shared by the theme incompatibility notices. `annotation`: whether the PHP
/// annotation is echoed (the PHP-rendered notices discard it).
pub fn update_links(ctx: &Ctx, need: Need, annotation: bool) -> String {
    let core = can(ctx, "update_core");
    let php = can(ctx, "update_php");
    let ann = |ctx: &Ctx| if annotation { update_php_annotation(ctx, "</p><p><em>", "</em>") } else { String::new() };
    let core_link = |ctx: &Ctx| sprintf(&format!(" {}", __(ctx, "<a href=\"%s\">Please update WordPress</a>.")), &[&self_admin_url(ctx, "update-core.php")]);
    let php_link = |ctx: &Ctx| sprintf(&format!(" {}", __(ctx, "<a href=\"%s\">Learn more about updating PHP</a>.")), &[&esc_url(ctx, &wp_get_update_php_url(ctx))]) + &ann(ctx);
    match need {
        Need::Both => {
            if core && php {
                sprintf(
                    &format!(" {}", __(ctx, "<a href=\"%1$s\">Please update WordPress</a>, and then <a href=\"%2$s\">learn more about updating PHP</a>.")),
                    &[&self_admin_url(ctx, "update-core.php"), &esc_url(ctx, &wp_get_update_php_url(ctx))],
                ) + &ann(ctx)
            } else if core {
                core_link(ctx)
            } else if php {
                php_link(ctx)
            } else {
                String::new()
            }
        }
        Need::Wp => if core { core_link(ctx) } else { String::new() },
        Need::Php => if php { php_link(ctx) } else { String::new() },
    }
}

/// "There is a new version of %s available, but it does not work with your …" + links.
pub fn new_version_incompat(ctx: &Ctx, need: Need, name: &str, annotation: bool) -> String {
    let msg = match need {
        Need::Both => __(ctx, "There is a new version of %s available, but it does not work with your versions of WordPress and PHP."),
        Need::Wp => __(ctx, "There is a new version of %s available, but it does not work with your version of WordPress."),
        Need::Php => __(ctx, "There is a new version of %s available, but it does not work with your version of PHP."),
    };
    sprintf(&msg, &[name]) + &update_links(ctx, need, annotation)
}

/// "This theme does not work with your …" + links.
pub fn theme_incompat(ctx: &Ctx, need: Need, annotation: bool) -> String {
    let msg = match need {
        Need::Both => __(ctx, "This theme does not work with your versions of WordPress and PHP."),
        Need::Wp => __(ctx, "This theme does not work with your version of WordPress."),
        Need::Php => __(ctx, "This theme does not work with your version of PHP."),
    };
    msg + &update_links(ctx, need, annotation)
}

fn need_of(wp_ok: bool, php_ok: bool) -> Option<Need> {
    match (wp_ok, php_ok) {
        (true, true) => None,
        (false, false) => Some(Need::Both),
        (false, true) => Some(Need::Wp),
        (true, false) => Some(Need::Php),
    }
}

fn b(v: &Value, k: &str) -> bool {
    v.get(k).is_some_and(truthy)
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).map(vs).unwrap_or_default()
}

/// `$transient->response` / `->no_update` of `update_themes` as stylesheet → entry.
fn transient_part(t: &Value, part: &str) -> IndexMap<String, Value> {
    t.get(part).map(php_entries).unwrap_or_default().into_iter().collect()
}

/// `static $themes_update` of `get_theme_update_available()`.
#[derive(Default)]
struct ThemesUpdateStatic(Option<Value>);

/// `get_theme_update_available( $theme )`: the update notice HTML (`None` = `false`).
pub fn get_theme_update_available(ctx: &Ctx, theme: &WpTheme) -> Option<String> {
    if !can(ctx, "update_themes") {
        return None;
    }
    let st = ctx.st::<ThemesUpdateStatic>();
    if st.borrow().0.is_none() {
        let t = rf_core::options::get_site_transient(ctx, "update_themes");
        st.borrow_mut().0 = Some(t);
    }
    let tu = st.borrow().0.clone().unwrap_or(Value::Null);
    let stylesheet = theme.get_stylesheet().to_string();
    let Some(update) = tu.get("response").and_then(|r| r.get(&stylesheet)).cloned() else {
        return Some(String::new());
    };
    let theme_name = vs(&theme.display(ctx, "Name", true, true));
    let details_url = rf_core::util::add_query_arg(&[("TB_iframe", Some("true")), ("width", Some("1024")), ("height", Some("800"))], &s(&update, "url"));
    let update_url = wp_nonce_url(ctx, &admin_url(ctx, &format!("update.php?action=upgrade-theme&amp;theme={}", rf_core::util::urlencode(&stylesheet))), &format!("upgrade-theme_{stylesheet}"));
    let new_version = s(&update, "new_version");
    let details_attr = format!(
        "class=\"thickbox open-plugin-details-modal\" aria-label=\"{}\"",
        esc_attr(ctx, &sprintf(&__(ctx, "View %1$s version %2$s details"), &[&theme_name, &new_version]))
    );
    let html = if !can(ctx, "update_themes") {
        sprintf(&format!("<p><strong>{}</strong></p>", __(ctx, "There is a new version of %1$s available. <a href=\"%2$s\" %3$s>View version %4$s details</a>.")), &[&theme_name, &esc_url(ctx, &details_url), &details_attr, &new_version])
    } else if !update.get("package").is_some_and(truthy) {
        sprintf(
            &format!("<p><strong>{}</strong></p>", __(ctx, "There is a new version of %1$s available. <a href=\"%2$s\" %3$s>View version %4$s details</a>. <em>Automatic update is unavailable for this theme.</em>")),
            &[&theme_name, &esc_url(ctx, &details_url), &details_attr, &new_version],
        )
    } else {
        let upd_attr = format!("aria-label=\"{}\" id=\"update-theme\" data-slug=\"{stylesheet}\"", esc_attr(ctx, &sprintf(&_x(ctx, "Update %s now", "theme"), &[&theme_name])));
        sprintf(
            &format!("<p><strong>{}</strong></p>", __(ctx, "There is a new version of %1$s available. <a href=\"%2$s\" %3$s>View version %4$s details</a> or <a href=\"%5$s\" %6$s>update now</a>.")),
            &[&theme_name, &esc_url(ctx, &details_url), &details_attr, &new_version, &update_url, &upd_attr],
        )
    };
    Some(html)
}

/// `wp_is_auto_update_forced_for_item( $type, $update, $item )`.
pub fn wp_is_auto_update_forced_for_item(ctx: &Ctx, ty: &str, update: Value, item: Value) -> Value {
    apply_filters(ctx, &format!("auto_update_{ty}"), update, &[item])
}

/// `wp_prepare_themes_for_js( $themes )`. `themes = None` prepares all allowed themes.
pub fn wp_prepare_themes_for_js(ctx: &Ctx, themes: Option<Vec<Rc<WpTheme>>>) -> Vec<Value> {
    let current_theme = rf_theme::dirs::get_stylesheet(ctx);
    let themes_arg = match &themes {
        Some(list) => Value::Array(list.iter().map(|t| json!(t.get_stylesheet())).collect()),
        None => Value::Null,
    };
    let pre = apply_filters(ctx, "pre_prepare_themes_for_js", json!([]), &[themes_arg, json!(current_theme)]);
    let pre_entries = php_entries(&pre);
    if !pre_entries.is_empty() {
        return pre_entries.into_iter().map(|(_, v)| v).collect();
    }
    let mut prepared: IndexMap<String, Value> = IndexMap::new();
    prepared.insert(current_theme.clone(), json!([]));
    let mut themes: IndexMap<String, Rc<WpTheme>> = match themes {
        Some(list) => list.into_iter().enumerate().map(|(i, t)| (i.to_string(), t)).collect(),
        None => {
            let mut all = wp_get_themes(ctx, &GetThemesArgs::default());
            if !all.contains_key(&current_theme) {
                all.insert(current_theme.clone(), wp_get_theme(ctx, "", ""));
            }
            all
        }
    };
    let mut updates: IndexMap<String, Value> = IndexMap::new();
    let mut no_updates: IndexMap<String, Value> = IndexMap::new();
    if can(ctx, "update_themes") {
        let t = rf_core::options::get_site_transient(ctx, "update_themes");
        updates = transient_part(&t, "response");
        no_updates = transient_part(&t, "no_update");
    }
    rf_theme::theme::sort_by_name(ctx, &mut themes);
    let mut parents: IndexMap<String, String> = IndexMap::new();
    let auto_updates: Vec<String> = php_entries(&get_site_option(ctx, "auto_update_themes", json!([]))).into_iter().map(|(_, v)| vs(&v)).collect();
    let can_edit_theme_options = can(ctx, "edit_theme_options");
    let can_customize = can(ctx, "customize");
    let auto_enabled_type = wp_is_auto_update_enabled_for_type(ctx, "theme");
    for theme in themes.values() {
        let slug = theme.get_stylesheet().to_string();
        let encoded_slug = rf_core::util::urlencode(&slug);
        let mut parent = Value::Bool(false);
        if let Some(p) = theme.parent() {
            parents.insert(slug.clone(), p.get_stylesheet().to_string());
            parent = p.display(ctx, "Name", true, true);
        }
        let is_block_theme = theme.is_block_theme(ctx);
        let mut customize_action: Option<String> = None;
        if is_block_theme && can_edit_theme_options {
            let mut a = admin_url(ctx, "site-editor.php");
            if current_theme != slug {
                a = rf_core::util::add_query_arg(&[("wp_theme_preview", Some(&slug))], &a);
            }
            customize_action = Some(a);
        } else if !is_block_theme && can_customize && can_edit_theme_options {
            customize_action = Some(rf_theme::mods::wp_customize_url(ctx, &slug));
        }
        if let Some(a) = customize_action.take() {
            let removable = rf_admin::util::wp_removable_query_args(ctx);
            let removable: Vec<&str> = removable.iter().map(String::as_str).collect();
            let uri = rf_core::util::remove_query_arg(&removable, &ctx.req.request_uri());
            let ret = rf_core::util::urlencode(&rf_formatting::escape::sanitize_url(ctx, &uri, None));
            let a = rf_core::util::add_query_arg(&[("return", Some(&ret))], &a);
            customize_action = Some(esc_url(ctx, &a));
        }
        let upd = updates.get(&slug);
        let update_requires_wp = upd.map(|u| s(u, "requires")).unwrap_or_default();
        let update_requires_php = upd.map(|u| s(u, "requires_php")).unwrap_or_default();
        let auto_update = auto_updates.contains(&slug);
        let auto_update_action = if auto_update { "disable-auto-update" } else { "enable-auto-update" };
        let (auto_update_supported, payload) = if let Some(u) = upd {
            (true, u.clone())
        } else if let Some(u) = no_updates.get(&slug) {
            (true, u.clone())
        } else {
            (
                false,
                json!({
                    "theme": slug,
                    "new_version": theme.get(ctx, "Version"),
                    "url": "",
                    "package": "",
                    "requires": theme.get(ctx, "RequiresWP"),
                    "requires_php": theme.get(ctx, "RequiresPHP"),
                }),
            )
        };
        let mut payload = payload;
        if let Value::Object(m) = &mut payload {
            m.insert("__class".into(), json!("stdClass"));
        }
        let forced = wp_is_auto_update_forced_for_item(ctx, "theme", Value::Null, payload);
        let activate = if can(ctx, "switch_themes") {
            json!(wp_nonce_url(ctx, &admin_url(ctx, &format!("themes.php?action=activate&amp;stylesheet={encoded_slug}")), &format!("switch-theme_{slug}")))
        } else {
            Value::Null
        };
        let delete = if can(ctx, "delete_themes") {
            json!(wp_nonce_url(ctx, &admin_url(ctx, &format!("themes.php?action=delete&amp;stylesheet={encoded_slug}")), &format!("delete-theme_{slug}")))
        } else {
            Value::Null
        };
        let autoupdate = if auto_enabled_type && can(ctx, "update_themes") {
            json!(wp_nonce_url(ctx, &admin_url(ctx, &format!("themes.php?action={auto_update_action}&amp;stylesheet={encoded_slug}")), "updates"))
        } else {
            Value::Null
        };
        let screenshot = theme.get_screenshot(ctx, "uri").map(Value::String).unwrap_or(Value::Bool(false));
        let has_update = upd.is_some();
        let update = get_theme_update_available(ctx, theme).map(Value::String).unwrap_or(Value::Bool(false));
        let entry = json!({
            "id": slug,
            "name": theme.display(ctx, "Name", true, true),
            "screenshot": [screenshot],
            "description": theme.display(ctx, "Description", true, true),
            "author": theme.display(ctx, "Author", false, true),
            "authorAndUri": theme.display(ctx, "Author", true, true),
            "tags": theme.display(ctx, "Tags", true, true),
            "version": theme.get(ctx, "Version"),
            "compatibleWP": is_wp_version_compatible(&theme.get_str(ctx, "RequiresWP")),
            "compatiblePHP": is_php_version_compatible(&theme.get_str(ctx, "RequiresPHP")),
            "updateResponse": {
                "compatibleWP": is_wp_version_compatible(&update_requires_wp),
                "compatiblePHP": is_php_version_compatible(&update_requires_php),
            },
            "parent": parent,
            "active": slug == current_theme,
            "hasUpdate": has_update,
            "hasPackage": upd.is_some_and(|u| u.get("package").is_some_and(truthy)),
            "update": update,
            "autoupdate": {
                "enabled": auto_update || truthy(&forced),
                "supported": auto_update_supported,
                "forced": forced,
            },
            "actions": {
                "activate": activate,
                "customize": customize_action,
                "delete": delete,
                "autoupdate": autoupdate,
            },
            "blockTheme": is_block_theme,
        });
        prepared.insert(slug, entry);
    }
    if let Some(parent) = parents.get(&current_theme)
        && let Some(Value::Object(actions)) = prepared.get_mut(parent).and_then(|p| p.get_mut("actions"))
    {
        actions.shift_remove("delete");
    }
    let v = Value::Object(prepared.into_iter().collect::<Map<String, Value>>());
    let v = apply_filters(ctx, "wp_prepare_themes_for_js", v, &[]);
    php_entries(&v).into_iter().map(|(_, v)| v).filter(truthy).collect()
}

/// `delete_theme( $stylesheet, $redirect )`: removes the theme directory (direct
/// filesystem access; no credentials form). `Ok(None)` = `false`.
pub fn delete_theme(ctx: &Ctx, stylesheet: &str) -> RfResult<Option<Result<(), WpError>>> {
    if stylesheet.is_empty() {
        return Ok(None);
    }
    let themes_dir = ctx.cfg().themes_dir();
    do_action(ctx, "delete_theme", &[json!(stylesheet)]);
    let theme = wp_get_theme(ctx, stylesheet, "");
    let theme_dir = themes_dir.join(stylesheet);
    let deleted = std::fs::remove_dir_all(&theme_dir).is_ok();
    do_action(ctx, "deleted_theme", &[json!(stylesheet), json!(deleted)]);
    if !deleted {
        return Ok(Some(Err(WpError::new("could_not_remove_theme", sprintf(&__(ctx, "Could not fully remove the theme %s."), &[stylesheet])))));
    }
    // Remove language files, silently.
    let lang_dir = ctx.cfg().content_dir().join("languages").join("themes");
    if let Ok(rd) = std::fs::read_dir(&lang_dir) {
        let prefix = format!("{stylesheet}-");
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().into_owned();
            if name.starts_with(&prefix) && (name.ends_with(".po") || name.ends_with(".mo") || name.ends_with(".l10n.php") || name.ends_with(".json")) {
                let _ = std::fs::remove_file(ent.path());
            }
        }
    }
    theme.cache_delete(ctx);
    rf_core::options::delete_site_transient(ctx, "update_themes")?;
    Ok(Some(Ok(())))
}

/// `wp_theme_auto_update_setting_template()`.
pub fn wp_theme_auto_update_setting_template(ctx: &Ctx) -> String {
    let notice = wp_get_admin_notice(ctx, "", &NoticeArgs { kind: "error".into(), additional_classes: vec!["notice-alt".into(), "inline".into(), "hidden".into()], ..Default::default() });
    let template = format!(
        "\n\t\t<div class=\"theme-autoupdate\">\n\t\t\t<# if ( data.autoupdate.supported ) {{ #>\n\t\t\t\t<# if ( data.autoupdate.forced === false ) {{ #>\n\t\t\t\t\t{}\n\t\t\t\t<# }} else if ( data.autoupdate.forced ) {{ #>\n\t\t\t\t\t{}\n\t\t\t\t<# }} else if ( data.autoupdate.enabled ) {{ #>\n\t\t\t\t\t<button type=\"button\" class=\"toggle-auto-update button-link\" data-slug=\"{{{{ data.id }}}}\" data-wp-action=\"disable\">\n\t\t\t\t\t\t<span class=\"dashicons dashicons-update spin hidden\" aria-hidden=\"true\"></span><span class=\"label\">{}</span>\n\t\t\t\t\t</button>\n\t\t\t\t<# }} else {{ #>\n\t\t\t\t\t<button type=\"button\" class=\"toggle-auto-update button-link\" data-slug=\"{{{{ data.id }}}}\" data-wp-action=\"enable\">\n\t\t\t\t\t\t<span class=\"dashicons dashicons-update spin hidden\" aria-hidden=\"true\"></span><span class=\"label\">{}</span>\n\t\t\t\t\t</button>\n\t\t\t\t<# }} #>\n\t\t\t<# }} #>\n\t\t\t<# if ( data.hasUpdate ) {{ #>\n\t\t\t\t<# if ( data.autoupdate.supported && data.autoupdate.enabled ) {{ #>\n\t\t\t\t\t<span class=\"auto-update-time\">\n\t\t\t\t<# }} else {{ #>\n\t\t\t\t\t<span class=\"auto-update-time hidden\">\n\t\t\t\t<# }} #>\n\t\t\t\t<br />{}</span>\n\t\t\t<# }} #>\n\t\t\t{}\n\t\t</div>\n\t",
        __(ctx, "Auto-updates disabled"),
        __(ctx, "Auto-updates enabled"),
        __(ctx, "Disable auto-updates"),
        __(ctx, "Enable auto-updates"),
        update_api::wp_get_auto_update_message(ctx),
        notice
    );
    vs(&apply_filters(ctx, "theme_auto_update_setting_template", json!(template), &[]))
}

fn notice_msg(ctx: &Ctx, msg: &str, id: &str, class: &str, dismissible: bool) {
    wp_admin_notice(ctx, msg, &NoticeArgs { id: id.into(), additional_classes: vec![class.into()], dismissible, ..Default::default() });
}

fn stylesheet_param(ctx: &Ctx) -> String {
    get(ctx, "stylesheet").unwrap_or_default()
}

fn handle_action(ctx: &Ctx, action: &str) -> RfResult<()> {
    let need_perm = |ctx: &Ctx, msg: &str| die_status(ctx, &format!("<h1>{}</h1><p>{}</p>", __(ctx, "You need a higher level of permission."), msg), 403);
    match action {
        "activate" => {
            let ss = stylesheet_param(ctx);
            check_admin_referer(ctx, &format!("switch-theme_{ss}"), "_wpnonce")?;
            let theme = wp_get_theme(ctx, &ss, "");
            if !theme.exists() || !theme.is_allowed() {
                return Err(die_status(ctx, &format!("<h1>{}</h1><p>{}</p>", __(ctx, "An error occurred."), __(ctx, "The requested theme does not exist.")), 403));
            }
            rf_theme::themes::switch_theme(ctx, theme.get_stylesheet())?;
            Err(redirect_exit(ctx, &admin_url(ctx, "themes.php?activated=true")))
        }
        "resume" => {
            let ss = stylesheet_param(ctx);
            check_admin_referer(ctx, &format!("resume-theme_{ss}"), "_wpnonce")?;
            if !rf_models::capabilities::current_user_can(ctx, "resume_theme", &[json!(ss)]) {
                return Err(need_perm(ctx, &__(ctx, "Sorry, you are not allowed to resume this theme.")));
            }
            let theme = wp_get_theme(ctx, &ss, "");
            if let Err(err) = resume_theme(ctx, theme.get_stylesheet(), &self_admin_url(ctx, "themes.php?error=resuming"))? {
                return Err(rf_auth::die::wp_die(ctx, err, "", rf_auth::die::DieArgs::default()));
            }
            Err(redirect_exit(ctx, &admin_url(ctx, "themes.php?resumed=true")))
        }
        "delete" => {
            let ss = stylesheet_param(ctx);
            check_admin_referer(ctx, &format!("delete-theme_{ss}"), "_wpnonce")?;
            let theme = wp_get_theme(ctx, &ss, "");
            if !can(ctx, "delete_themes") {
                return Err(need_perm(ctx, &__(ctx, "Sorry, you are not allowed to delete this item.")));
            }
            if !theme.exists() {
                return Err(die_status(ctx, &format!("<h1>{}</h1><p>{}</p>", __(ctx, "An error occurred while deleting the theme."), __(ctx, "The requested theme does not exist.")), 403));
            }
            let active = wp_get_theme(ctx, "", "");
            if active.get_str(ctx, "Template") == ss && active.get(ctx, "Template") != Value::Bool(false) {
                return Err(redirect_exit(ctx, &admin_url(ctx, "themes.php?delete-active-child=true")));
            }
            delete_theme(ctx, &ss)?;
            Err(redirect_exit(ctx, &admin_url(ctx, "themes.php?deleted=true")))
        }
        "enable-auto-update" | "disable-auto-update" => {
            let enable = action == "enable-auto-update";
            if !(can(ctx, "update_themes") && wp_is_auto_update_enabled_for_type(ctx, "theme")) {
                let m = if enable { "Sorry, you are not allowed to enable themes automatic updates." } else { "Sorry, you are not allowed to disable themes automatic updates." };
                return Err(die(ctx, &__(ctx, m)));
            }
            check_admin_referer(ctx, "updates", "_wpnonce")?;
            let all = wp_get_themes(ctx, &GetThemesArgs::default());
            let ss = stylesheet_param(ctx);
            let mut entries = php_entries(&get_site_option(ctx, "auto_update_themes", json!([])));
            if enable {
                entries_push(&mut entries, json!(ss));
                entries = entries_unique(entries);
            } else {
                entries.retain(|(_, v)| vs(v) != ss);
            }
            entries.retain(|(_, v)| all.contains_key(&vs(v)));
            update_site_option(ctx, "auto_update_themes", php_from_entries(entries))?;
            let q = if enable { "themes.php?enabled-auto-update=true" } else { "themes.php?disabled-auto-update=true" };
            Err(redirect_exit(ctx, &admin_url(ctx, q)))
        }
        _ => Ok(()),
    }
}

/// `resume_theme( $theme, $redirect )`: for the active theme (or its parent) first
/// redirects to `$redirect` (overridden on success). The paused-extensions storage only
/// exists in recovery mode, which RustFolio never enters, so `wp_paused_themes()->delete()`
/// fails and this returns the `could_not_resume_theme` error exactly like PHP outside
/// recovery mode. (PHP's sandboxed `include` of the theme's `functions.php` has no
/// equivalent.)
pub fn resume_theme(ctx: &Ctx, theme: &str, redirect: &str) -> RfResult<Result<(), WpError>> {
    let extension = theme.split('/').next().unwrap_or_default();
    if !redirect.is_empty() {
        // `str_contains( $wp_stylesheet_path, $extension )` (or the template path).
        let in_path = |p: String| p.contains(extension);
        if in_path(rf_theme::dirs::get_stylesheet_directory(ctx)) || in_path(rf_theme::dirs::get_template_directory(ctx)) {
            let nonce = create_nonce(ctx, &format!("theme-resume-error_{theme}"));
            rf_auth::redirect::wp_redirect(ctx, &rf_core::util::add_query_arg(&[("_error_nonce", Some(&nonce))], redirect), 302)?;
        }
    }
    Ok(Err(WpError::new("could_not_resume_theme", __(ctx, "Could not resume the theme."))))
}

/// `$current_theme_actions`: buttons for the active theme's Appearance submenu items.
fn current_theme_actions(ctx: &Ctx) -> Vec<String> {
    let (submenu, self_, parent_file) = rf_admin::state::read_state(ctx, |s| (s.submenu.clone(), s.self_.clone(), s.parent_file.clone().unwrap_or_default()));
    let mut out = Vec::new();
    let Some(list) = submenu.get("themes.php") else { return out };
    let forbidden = ["themes.php", "theme-editor.php", "site-editor.php", "edit.php?post_type=wp_navigation"];
    let abspath = ctx.cfg().web_root.clone();
    for (_, item) in &list.items {
        let slug = item.get(2);
        if forbidden.contains(&slug) || slug.starts_with("customize.php") {
            continue;
        }
        let class = if (self_ == slug && parent_file.is_empty()) || (!parent_file.is_empty() && slug == parent_file) { " current" } else { "" };
        let name = item.get(0);
        if let Some(sub) = submenu.get(slug).filter(|l| !l.items.is_empty()) {
            let first = sub.items[0].1.get(2).to_string();
            let hook = rf_admin::menu::get_plugin_page_hook(ctx, &first, slug);
            if ctx.cfg().plugins_dir().join(&first).exists() || hook.is_some_and(|h| !h.is_empty()) {
                out.push(format!("<a class='button button-compact{class}' href='admin.php?page={first}'>{name}</a>"));
            } else {
                out.push(format!("<a class='button button-compact{class}' href='{first}'>{name}</a>"));
            }
        } else if !slug.is_empty() && can(ctx, item.get(1)) {
            let mut menu_file = slug.to_string();
            if can(ctx, "customize") {
                if menu_file == "custom-header" {
                    out.push(format!("<a class='button button-compact hide-if-no-customize{class}' href='customize.php?autofocus[control]=header_image'>{name}</a>"));
                } else if menu_file == "custom-background" {
                    out.push(format!("<a class='button button-compact hide-if-no-customize{class}' href='customize.php?autofocus[control]=background_image'>{name}</a>"));
                }
            }
            if let Some(p) = menu_file.find('?') {
                menu_file.truncate(p);
            }
            if !menu_file.is_empty() && abspath.join("wp-admin").join(&menu_file).exists() {
                out.push(format!("<a class='button button-compact{class}' href='{slug}'>{name}</a>"));
            } else {
                out.push(format!("<a class='button button-compact{class}' href='themes.php?page={slug}'>{name}</a>"));
            }
        }
    }
    out
}

/// `wp-admin/themes.php`.
pub fn themes_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "switch_themes") && !can(ctx, "edit_theme_options") {
        return Err(die_status(ctx, &format!("<h1>{}</h1><p>{}</p>", __(ctx, "You need a higher level of permission."), __(ctx, "Sorry, you are not allowed to edit theme options on this site.")), 403));
    }
    if can(ctx, "switch_themes")
        && let Some(action) = get(ctx, "action")
    {
        handle_action(ctx, &action)?;
    }
    let title = __(ctx, "Themes");
    rf_admin::state::set_title(ctx, &title);
    rf_admin::state::set_parent_file(ctx, "themes.php");
    if let Some(screen) = get_current_screen(ctx) {
        let mut sc = screen.borrow_mut();
        if can(ctx, "switch_themes") {
            let help_overview = format!(
                "<p>{}</p><p>{}</p><ul><li>{}</li><li>{}</li><li>{}</li><li>{}</li></ul><p>{}</p><p>{} <span id=\"live-search-desc\">{}</span></p>",
                __(ctx, "This screen is used for managing your installed themes. Aside from the default theme(s) included with your WordPress installation, themes are designed and developed by third parties."),
                __(ctx, "From this screen you can:"),
                __(ctx, "Hover or tap to see Activate and Live Preview buttons."),
                __(ctx, "Click Customize for the active theme or Live Preview for any other theme to see a live preview."),
                __(ctx, "Click on a theme to open the Theme Details dialog and see the theme name, version, author, description, tags, and the Delete link."),
                __(ctx, "Use the buttons at the top of the dialog, or <code>alt</code>/<code>option</code> plus the left or right arrow keys on your keyboard, to navigate between themes quickly."),
                __(ctx, "The active theme is displayed highlighted as the first theme."),
                __(ctx, "The search for installed themes will search for terms in their name, description, author, or tag."),
                __(ctx, "The search results will be updated as you type."),
            );
            sc.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &help_overview));
        }
        if can(ctx, "install_themes") {
            let help_install = format!(
                "<p>{}</p>",
                sprintf(&__(ctx, "If you would like to see more themes to choose from, click on the &#8220;Add Theme&#8221; button and you will be able to browse or search for additional themes from the <a href=\"%s\">WordPress Theme Directory</a>. Themes in the WordPress Theme Directory are designed and developed by third parties, and are compatible with the license WordPress uses. Oh, and they are free!"), &[&__(ctx, "https://wordpress.org/themes/")])
            );
            sc.add_help_tab(ctx, HelpTab::new("adding-themes", &__(ctx, "Adding Themes"), &help_install));
        }
        if can(ctx, "edit_theme_options") && can(ctx, "customize") {
            let help_customize = format!(
                "<p>{}</p><p>{}</p><p>{}</p>",
                __(ctx, "Tap or hover on any theme then click the Live Preview button to see a live preview of that theme and change theme options in a separate, full-screen view. You can also find a Live Preview button at the bottom of the theme details screen. Any installed theme can be previewed and customized in this way."),
                __(ctx, "The theme being previewed is fully interactive &mdash; navigate to different pages to see how the theme handles posts, archives, and other page templates. The settings may differ depending on what theme features the theme being previewed supports. To accept the new settings and activate the theme all in one step, click the Activate &amp; Publish button above the menu."),
                __(ctx, "When previewing on smaller monitors, you can use the collapse icon at the bottom of the left-hand pane. This will hide the pane, giving you more room to preview your site in the new theme. To bring the pane back, click on the collapse icon again."),
            );
            sc.add_help_tab(ctx, HelpTab::new("customize-preview-themes", &__(ctx, "Previewing and Customizing"), &help_customize));
        }
        let mut sidebar_auto = String::new();
        if can(ctx, "update_themes") && wp_is_auto_update_enabled_for_type(ctx, "theme") {
            let t = format!(
                "<p>{}</p><p>{}</p>",
                __(ctx, "Auto-updates can be enabled or disabled for each individual theme. Themes with auto-updates enabled will display the estimated date of the next auto-update. Auto-updates depends on the WP-Cron task scheduling system."),
                __(ctx, "Please note: Third-party themes and plugins, or custom code, may override WordPress scheduling.")
            );
            sc.add_help_tab(ctx, HelpTab::new("plugins-themes-auto-updates", &__(ctx, "Auto-updates"), &t));
            sidebar_auto = format!("<p>{}</p>", __(ctx, "<a href=\"https://wordpress.org/documentation/article/plugins-themes-auto-updates/\">Documentation on Auto-updates</a>"));
        }
        sc.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p>{sidebar_auto}<p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/work-with-themes/\">Documentation on Using Themes</a>"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/appearance-themes-screen/\">Documentation on Managing Themes</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    let themes = if can(ctx, "switch_themes") { wp_prepare_themes_for_js(ctx, None) } else { wp_prepare_themes_for_js(ctx, Some(vec![wp_get_theme(ctx, "", "")])) };
    let can_install = can(ctx, "install_themes");
    let admin_path = url_path(&admin_url(ctx, ""));
    rf_assets::scripts::wp_localize_script(
        ctx,
        "theme",
        "_wpThemeSettings",
        json!({
            "themes": themes,
            "settings": {
                "canInstall": can_install,
                "installURI": if can_install { json!(admin_url(ctx, "theme-install.php")) } else { Value::Null },
                "confirmDelete": __(ctx, "Are you sure you want to delete this theme?\n\nClick 'Cancel' to go back, 'OK' to confirm the delete."),
                "adminUrl": admin_path,
            },
            "l10n": {
                "addNew": __(ctx, "Add Theme"),
                "search": __(ctx, "Search installed themes"),
                "themesFound": __(ctx, "Number of Themes found: %d"),
                "noThemesFound": __(ctx, "No themes found. Try a different search."),
                "themeViewed": __(ctx, "Theme details: %s"),
            },
        }),
    );
    add_thickbox(ctx);
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "theme");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
    admin_header(ctx)?;
    render(ctx, &themes, can_install)?;
    update_api::wp_print_request_filesystem_credentials_modal(ctx);
    update_api::wp_print_admin_notice_templates(ctx);
    update_api::wp_print_update_row_templates(ctx);
    rf_assets::scripts::wp_localize_script(ctx, "updates", "_wpUpdatesItemCounts", json!({ "totals": rf_admin::menu::wp_get_update_data(ctx) }));
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `parse_url( $url, PHP_URL_PATH )`.
fn url_path(url: &str) -> Value {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    match rest.find('/') {
        Some(i) => {
            let p = &rest[i..];
            let p = p.split(['?', '#']).next().unwrap_or("");
            json!(p)
        }
        None => Value::Null,
    }
}

fn render(ctx: &Ctx, themes: &[Value], can_install: bool) -> RfResult<()> {
    e(ctx, "\n<div class=\"wrap\">\n\t<h1 class=\"wp-heading-inline\">");
    e(ctx, &esc_html__(ctx, "Themes"));
    e(ctx, "\t\t<span class=\"title-count theme-count\">");
    if get(ctx, "search").is_some_and(|s| truthy(&json!(s))) {
        e(ctx, &__(ctx, "&hellip;"));
    } else {
        e(ctx, &themes.len().to_string());
    }
    e(ctx, "</span>\n\t</h1>\n\t");
    if can_install {
        e(ctx, "\t\t<a href=\"");
        e(ctx, &esc_url(ctx, &admin_url(ctx, "theme-install.php")));
        e(ctx, "\" class=\"hide-if-no-js page-title-action\">");
        e(ctx, &esc_html__(ctx, "Add Theme"));
        e(ctx, "</a>\n\t");
    }
    e(ctx, "\t<hr class=\"wp-header-end\">\n\t<form class=\"search-form search-themes\"><p class=\"search-box\"></p></form>\n\n");
    let home = esc_url(ctx, &rf_core::links::home_url(ctx, "/"));
    if !rf_theme::themes::validate_current_theme(ctx)? || get_isset(ctx, "broken") {
        notice_msg(ctx, &__(ctx, "The active theme is broken. Reverting to the default theme."), "message1", "updated", true);
    } else if get_isset(ctx, "activated") {
        let m = if get_isset(ctx, "previewed") { __(ctx, "Settings saved and theme activated.") } else { __(ctx, "New theme activated.") };
        notice_msg(ctx, &format!("{m} <a href=\"{home}\">{}</a>", __(ctx, "Visit site")), "message2", "updated", true);
    } else if get_isset(ctx, "deleted") {
        notice_msg(ctx, &__(ctx, "Theme deleted."), "message3", "updated", true);
    } else if get_isset(ctx, "delete-active-child") {
        notice_msg(ctx, &__(ctx, "You cannot delete a theme while it has an active child theme."), "message4", "error", false);
    } else if get_isset(ctx, "resumed") {
        notice_msg(ctx, &__(ctx, "Theme resumed."), "message5", "updated", true);
    } else if get(ctx, "error").as_deref() == Some("resuming") {
        notice_msg(ctx, &__(ctx, "Theme could not be resumed because it triggered a <strong>fatal error</strong>."), "message6", "error", false);
    } else if get_isset(ctx, "enabled-auto-update") {
        notice_msg(ctx, &__(ctx, "Theme will be auto-updated."), "message7", "updated", true);
    } else if get_isset(ctx, "disabled-auto-update") {
        notice_msg(ctx, &__(ctx, "Theme will no longer be auto-updated."), "message8", "updated", true);
    }
    let current_theme = wp_get_theme(ctx, "", "");
    if let Some(err) = current_theme.errors() {
        wp_admin_notice(ctx, &format!("<strong>{}</strong> {}", __(ctx, "Error:"), err.get_error_message()), &NoticeArgs { additional_classes: vec!["error".into()], ..Default::default() });
    }
    let current_theme_actions = current_theme_actions(ctx);
    let mut class_name = "theme-browser".to_string();
    if get(ctx, "search").is_some_and(|s| truthy(&json!(s))) {
        class_name.push_str(" search-loading");
    }
    e(ctx, "<div class=\"");
    e(ctx, &esc_attr(ctx, &class_name));
    e(ctx, "\">\n\t<div class=\"themes wp-clearfix\">\n\n");
    for theme in themes {
        render_theme(ctx, theme);
    }
    e(ctx, "\t</div>\n</div>\n<div class=\"theme-overlay\" tabindex=\"0\" role=\"dialog\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Theme Details"));
    e(ctx, "\"></div>\n\n<p class=\"no-themes\">");
    e(ctx, &__(ctx, "No themes found. Try a different search."));
    e(ctx, "</p>\n\n");
    render_broken(ctx);
    e(ctx, "</div><!-- .wrap -->\n\n");
    render_js_templates(ctx, &current_theme_actions);
    Ok(())
}

/// One server-rendered `.theme` card (synchronized with `tmpl-theme`).
fn render_theme(ctx: &Ctx, theme: &Value) {
    let id = s(theme, "id");
    let name = s(theme, "name");
    let aria_action = format!("{id}-action");
    let aria_name = format!("{id}-name");
    let active = b(theme, "active");
    let compatible_wp = b(theme, "compatibleWP");
    let compatible_php = b(theme, "compatiblePHP");
    let actions = theme.get("actions").cloned().unwrap_or(Value::Null);
    e(ctx, "<div class=\"theme");
    if active {
        e(ctx, " active");
    }
    e(ctx, "\">\n\t");
    let shot = theme.get("screenshot").and_then(|v| v.get(0)).cloned().unwrap_or(Value::Null);
    if truthy(&shot) {
        e(ctx, "\t\t<div class=\"theme-screenshot\">\n\t\t\t<img src=\"");
        e(ctx, &esc_url(ctx, &format!("{}?ver={}", vs(&shot), s(theme, "version"))));
        e(ctx, "\" alt=\"\" />\n\t\t</div>\n\t");
    } else {
        e(ctx, "\t\t<div class=\"theme-screenshot blank\"></div>\n\t");
    }
    e(ctx, "\n\t");
    if b(theme, "hasUpdate") {
        e(ctx, "\t\t");
        let ur = theme.get("updateResponse").cloned().unwrap_or(Value::Null);
        match need_of(b(&ur, "compatibleWP"), b(&ur, "compatiblePHP")) {
            None => {
                let m = if b(theme, "hasPackage") {
                    __(ctx, "New version available. <button class=\"button-link\" type=\"button\">Update now</button>")
                } else {
                    __(ctx, "New version available.")
                };
                wp_admin_notice(ctx, &m, &NoticeArgs { kind: "warning".into(), additional_classes: vec!["notice-alt".into(), "inline".into(), "update-message".into()], ..Default::default() });
            }
            Some(need) => {
                let m = new_version_incompat(ctx, need, &name, false);
                wp_admin_notice(ctx, &m, &NoticeArgs { kind: "error".into(), additional_classes: vec!["notice-alt".into(), "inline".into(), "update-message".into()], ..Default::default() });
            }
        }
    }
    if let Some(need) = need_of(compatible_wp, compatible_php) {
        let m = theme_incompat(ctx, need, false);
        wp_admin_notice(ctx, &m, &NoticeArgs { kind: "error".into(), additional_classes: vec!["inline".into(), "notice-alt".into()], ..Default::default() });
    }
    let details_aria_label = sprintf(&_x(ctx, "View Theme Details for %s", "theme"), &[&name]);
    e(ctx, "\t<button type=\"button\" class=\"more-details\" id=\"");
    e(ctx, &esc_attr(ctx, &aria_action));
    e(ctx, "\"\n\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &details_aria_label));
    e(ctx, "\"\n\t>");
    e(ctx, &__(ctx, "Theme Details"));
    e(ctx, "</button>\n\t<div class=\"theme-author\">\n\t\t");
    printf(ctx, &__(ctx, "By %s"), &[&s(theme, "author")]);
    e(ctx, "\t</div>\n\n\t<div class=\"theme-id-container\">\n\t\t");
    if active {
        e(ctx, "\t\t\t<h2 class=\"theme-name\" id=\"");
        e(ctx, &esc_attr(ctx, &aria_name));
        e(ctx, "\">\n\t\t\t\t<span>");
        e(ctx, &_x(ctx, "Active:", "theme"));
        e(ctx, "</span> ");
        e(ctx, &name);
        e(ctx, "\t\t\t</h2>\n\t\t");
    } else {
        e(ctx, "\t\t\t<h2 class=\"theme-name\" id=\"");
        e(ctx, &esc_attr(ctx, &aria_name));
        e(ctx, "\">");
        e(ctx, &name);
        e(ctx, "</h2>\n\t\t");
    }
    e(ctx, "\n\t\t<div class=\"theme-actions\">\n\t\t");
    if active {
        e(ctx, "\t\t\t");
        if truthy(&actions.get("customize").cloned().unwrap_or(Value::Null)) && can(ctx, "edit_theme_options") && can(ctx, "customize") {
            let customize_aria_label = sprintf(&_x(ctx, "Customize %s", "theme"), &[&name]);
            e(ctx, "\t\t\t\t<a class=\"button button-compact button-primary customize load-customize hide-if-no-customize\"\n\t\t\t\t\thref=\"");
            e(ctx, &esc_url(ctx, &s(&actions, "customize")));
            e(ctx, "\"\n\t\t\t\t\taria-label=\"");
            e(ctx, &esc_attr(ctx, &customize_aria_label));
            e(ctx, "\"\n\t\t\t\t>");
            e(ctx, &__(ctx, "Customize"));
            e(ctx, "</a>\n\t\t\t");
        }
        e(ctx, "\t\t");
    } else if compatible_wp && compatible_php {
        e(ctx, "\t\t\t");
        let aria_label = sprintf(&_x(ctx, "Activate %s", "theme"), &["{{ data.name }}"]);
        e(ctx, "\t\t\t<a class=\"button button-compact activate\"\n\t\t\t\thref=\"");
        e(ctx, &esc_url(ctx, &s(&actions, "activate")));
        e(ctx, "\"\n\t\t\t\taria-label=\"");
        e(ctx, &esc_attr(ctx, &aria_label));
        e(ctx, "\"\n\t\t\t>");
        e(ctx, &__(ctx, "Activate"));
        e(ctx, "</a>\n\n\t\t\t");
        if can(ctx, "edit_theme_options") && (b(theme, "blockTheme") || can(ctx, "customize")) {
            let live_preview_aria_label = sprintf(&_x(ctx, "Live Preview %s", "theme"), &["{{ data.name }}"]);
            e(ctx, "\t\t\t\t<a class=\"button button-compact button-primary load-customize hide-if-no-customize\"\n\t\t\t\t\thref=\"");
            e(ctx, &esc_url(ctx, &s(&actions, "customize")));
            e(ctx, "\"\n\t\t\t\t\taria-label=\"");
            e(ctx, &esc_attr(ctx, &live_preview_aria_label));
            e(ctx, "\"\n\t\t\t\t>");
            e(ctx, &__(ctx, "Live Preview"));
            e(ctx, "</a>\n\t\t\t");
        }
        e(ctx, "\t\t");
    } else {
        e(ctx, "\t\t\t");
        let aria_label = sprintf(&_x(ctx, "Cannot Activate %s", "theme"), &["{{ data.name }}"]);
        e(ctx, "\t\t\t<a class=\"button button-compact disabled\"\n\t\t\t\taria-label=\"");
        e(ctx, &esc_attr(ctx, &aria_label));
        e(ctx, "\"\n\t\t\t>");
        e(ctx, &_x(ctx, "Cannot Activate", "theme"));
        e(ctx, "</a>\n\n\t\t\t");
        if can(ctx, "edit_theme_options") && can(ctx, "customize") {
            let live_preview_aria_label = sprintf(&_x(ctx, "Live Preview %s", "theme"), &["{{ data.name }}"]);
            e(ctx, "\t\t\t\t<a class=\"button button-compact button-primary hide-if-no-customize disabled\"\n\t\t\t\t\taria-label=\"");
            e(ctx, &esc_attr(ctx, &live_preview_aria_label));
            e(ctx, "\"\n\t\t\t\t>");
            e(ctx, &__(ctx, "Live Preview"));
            e(ctx, "</a>\n\t\t\t");
        }
        e(ctx, "\t\t");
    }
    e(ctx, "\n\t\t</div>\n\t</div>\n</div>\n");
}

/// The "Broken Themes" table.
fn render_broken(ctx: &Ctx) {
    let broken = wp_get_themes(ctx, &GetThemesArgs { errors: Some(true) });
    if broken.is_empty() {
        return;
    }
    e(ctx, "\n<div class=\"broken-themes\">\n<h3>");
    e(ctx, &__(ctx, "Broken Themes"));
    e(ctx, "</h3>\n<p>");
    e(ctx, &__(ctx, "The following themes are installed but incomplete."));
    e(ctx, "</p>\n\n\t");
    let can_resume = can(ctx, "resume_themes");
    let can_delete = can(ctx, "delete_themes");
    let can_install = can(ctx, "install_themes");
    e(ctx, "<table>\n\t<tr>\n\t\t<th>");
    e(ctx, &_x(ctx, "Name", "theme name"));
    e(ctx, "</th>\n\t\t<th>");
    e(ctx, &__(ctx, "Description"));
    e(ctx, "</th>\n\t\t");
    for (i, flag) in [can_resume, can_delete, can_install].into_iter().enumerate() {
        if i > 0 {
            e(ctx, "\t\t");
        }
        if flag {
            e(ctx, "\t\t\t<td></td>\n\t\t");
        }
    }
    e(ctx, "\t</tr>\n\t");
    for t in broken.values() {
        let err = t.errors().unwrap_or_else(|| WpError::new("", ""));
        e(ctx, "\t\t<tr>\n\t\t\t<td>");
        if truthy(&t.get(ctx, "Name")) {
            e(ctx, &vs(&t.display(ctx, "Name", true, true)));
        } else {
            e(ctx, &esc_html(ctx, t.get_stylesheet()));
        }
        e(ctx, "</td>\n\t\t\t<td>");
        e(ctx, err.get_error_message());
        e(ctx, "</td>\n\t\t\t");
        let stylesheet = t.get_stylesheet().to_string();
        if can_resume {
            if err.get_error_code() == "theme_paused" {
                let url = rf_core::util::add_query_arg(&[("action", Some("resume")), ("stylesheet", Some(&rf_core::util::urlencode(&stylesheet)))], &admin_url(ctx, "themes.php"));
                let url = wp_nonce_url(ctx, &url, &format!("resume-theme_{stylesheet}"));
                e(ctx, "\t\t\t\t\t<td><a href=\"");
                e(ctx, &esc_url(ctx, &url));
                e(ctx, "\" class=\"button resume-theme\">");
                e(ctx, &__(ctx, "Resume"));
                e(ctx, "</a></td>\n\t\t\t\t\t");
            } else {
                e(ctx, "\t\t\t\t\t<td></td>\n\t\t\t\t\t");
            }
        }
        if can_delete {
            let url = rf_core::util::add_query_arg(&[("action", Some("delete")), ("stylesheet", Some(&rf_core::util::urlencode(&stylesheet)))], &admin_url(ctx, "themes.php"));
            let url = wp_nonce_url(ctx, &url, &format!("delete-theme_{stylesheet}"));
            e(ctx, "\t\t\t\t<td><a href=\"");
            e(ctx, &esc_url(ctx, &url));
            e(ctx, "\" class=\"button delete-theme\">");
            e(ctx, &__(ctx, "Delete"));
            e(ctx, "</a></td>\n\t\t\t\t");
        }
        // Installing a missing parent needs themes_api() (WordPress.org), which fails
        // offline: no "Install Parent Theme" button.
        let _ = can_install;
        e(ctx, "\t\t</tr>\n\t\t");
    }
    e(ctx, "</table>\n</div>\n\n\t");
}

/// The `tmpl-theme` and `tmpl-theme-single` JS templates.
fn render_js_templates(ctx: &Ctx, current_theme_actions: &[String]) {
    e(ctx, "<script id=\"tmpl-theme\" type=\"text/template\">\n\t<# if ( data.screenshot[0] ) { #>\n\t\t<div class=\"theme-screenshot\">\n\t\t\t<img src=\"{{ data.screenshot[0] }}?ver={{ data.version }}\" alt=\"\" />\n\t\t</div>\n\t<# } else { #>\n\t\t<div class=\"theme-screenshot blank\"></div>\n\t<# } #>\n\n\t<# if ( data.hasUpdate ) { #>\n\t\t<# if ( data.updateResponse.compatibleWP && data.updateResponse.compatiblePHP ) { #>\n\t\t\t<div class=\"update-message notice inline notice-warning notice-alt\"><p>\n\t\t\t\t<# if ( data.hasPackage ) { #>\n\t\t\t\t\t");
    e(ctx, &__(ctx, "New version available. <button class=\"button-link\" type=\"button\">Update now</button>"));
    e(ctx, "\t\t\t\t<# } else { #>\n\t\t\t\t\t");
    e(ctx, &__(ctx, "New version available."));
    e(ctx, "\t\t\t\t<# } #>\n\t\t\t</p></div>\n\t\t<# } else { #>\n\t\t\t<div class=\"update-message notice inline notice-error notice-alt\"><p>\n\t\t\t\t<# if ( ! data.updateResponse.compatibleWP && ! data.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t");
    e(ctx, &new_version_incompat(ctx, Need::Both, "{{{ data.name }}}", true));
    e(ctx, "\t\t\t\t<# } else if ( ! data.updateResponse.compatibleWP ) { #>\n\t\t\t\t\t");
    e(ctx, &new_version_incompat(ctx, Need::Wp, "{{{ data.name }}}", true));
    e(ctx, "\t\t\t\t<# } else if ( ! data.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t");
    e(ctx, &new_version_incompat(ctx, Need::Php, "{{{ data.name }}}", true));
    e(ctx, "\t\t\t\t<# } #>\n\t\t\t</p></div>\n\t\t<# } #>\n\t<# } #>\n\n\t<# if ( ! data.compatibleWP || ! data.compatiblePHP ) { #>\n\t\t<div class=\"notice notice-error notice-alt\"><p>\n\t\t\t<# if ( ! data.compatibleWP && ! data.compatiblePHP ) { #>\n\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Both, true));
    e(ctx, "\t\t\t<# } else if ( ! data.compatibleWP ) { #>\n\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Wp, true));
    e(ctx, "\t\t\t<# } else if ( ! data.compatiblePHP ) { #>\n\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Php, true));
    e(ctx, "\t\t\t<# } #>\n\t\t</p></div>\n\t<# } #>\n\n\t");
    let details_aria_label = sprintf(&_x(ctx, "View Theme Details for %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t<button type=\"button\" class=\"more-details\" id=\"{{ data.id }}-action\"\n\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &details_aria_label));
    e(ctx, "\"\n\t>");
    e(ctx, &__(ctx, "Theme Details"));
    e(ctx, "</button>\n\t<div class=\"theme-author\">\n\t\t");
    printf(ctx, &__(ctx, "By %s"), &["{{{ data.author }}}"]);
    e(ctx, "\t</div>\n\n\t<div class=\"theme-id-container\">\n\t\t<# if ( data.active ) { #>\n\t\t\t<h2 class=\"theme-name\" id=\"{{ data.id }}-name\">\n\t\t\t\t<span>");
    e(ctx, &_x(ctx, "Active:", "theme"));
    e(ctx, "</span> {{{ data.name }}}\n\t\t\t</h2>\n\t\t<# } else { #>\n\t\t\t<h2 class=\"theme-name\" id=\"{{ data.id }}-name\">{{{ data.name }}}</h2>\n\t\t<# } #>\n\n\t\t<div class=\"theme-actions\">\n\t\t\t<# if ( data.active ) { #>\n\t\t\t\t<# if ( data.actions.customize ) { #>\n\t\t\t\t\t");
    let customize_aria_label = sprintf(&_x(ctx, "Customize %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<a class=\"button button-compact button-primary customize load-customize hide-if-no-customize\"\n\t\t\t\t\t\thref=\"{{{ data.actions.customize }}}\"\n\t\t\t\t\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &customize_aria_label));
    e(ctx, "\"\n\t\t\t\t\t>");
    e(ctx, &__(ctx, "Customize"));
    e(ctx, "</a>\n\t\t\t\t<# } #>\n\t\t\t<# } else { #>\n\t\t\t\t<# if ( data.compatibleWP && data.compatiblePHP ) { #>\n\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Activate %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<a class=\"button button-compact activate\"\n\t\t\t\t\t\thref=\"{{{ data.actions.activate }}}\"\n\t\t\t\t\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\"\n\t\t\t\t\t>");
    e(ctx, &__(ctx, "Activate"));
    e(ctx, "</a>\n\n\t\t\t\t\t");
    let live_preview_aria_label = sprintf(&_x(ctx, "Live Preview %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<a class=\"button button-compact button-primary load-customize hide-if-no-customize\"\n\t\t\t\t\t\thref=\"{{{ data.actions.customize }}}\"\n\t\t\t\t\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &live_preview_aria_label));
    e(ctx, "\"\n\t\t\t\t\t>");
    e(ctx, &__(ctx, "Live Preview"));
    e(ctx, "</a>\n\t\t\t\t<# } else { #>\n\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Cannot Activate %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<a class=\"button button-compact disabled\"\n\t\t\t\t\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\"\n\t\t\t\t\t>");
    e(ctx, &_x(ctx, "Cannot Activate", "theme"));
    e(ctx, "</a>\n\n\t\t\t\t\t");
    let live_preview_aria_label = sprintf(&_x(ctx, "Live Preview %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<a class=\"button button-compact button-primary hide-if-no-customize disabled\"\n\t\t\t\t\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &live_preview_aria_label));
    e(ctx, "\"\n\t\t\t\t\t>");
    e(ctx, &__(ctx, "Live Preview"));
    e(ctx, "</a>\n\t\t\t\t<# } #>\n\t\t\t<# } #>\n\t\t</div>\n\t</div>\n</script>\n\n<script id=\"tmpl-theme-single\" type=\"text/template\">\n\t<div class=\"theme-backdrop\"></div>\n\t<div class=\"theme-wrap wp-clearfix\" role=\"document\">\n\t\t<div class=\"theme-header\">\n\t\t\t<button class=\"left dashicons dashicons-no\"><span class=\"screen-reader-text\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Show previous theme"));
    e(ctx, "\t\t\t</span></button>\n\t\t\t<button class=\"right dashicons dashicons-no\"><span class=\"screen-reader-text\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Show next theme"));
    e(ctx, "\t\t\t</span></button>\n\t\t\t<button class=\"close dashicons dashicons-no\"><span class=\"screen-reader-text\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Close details dialog"));
    e(ctx, "\t\t\t</span></button>\n\t\t</div>\n\t\t<div class=\"theme-about wp-clearfix\">\n\t\t\t<div class=\"theme-screenshots\">\n\t\t\t<# if ( data.screenshot[0] ) { #>\n\t\t\t\t<div class=\"screenshot\"><img src=\"{{ data.screenshot[0] }}?ver={{ data.version }}\" alt=\"\" /></div>\n\t\t\t<# } else { #>\n\t\t\t\t<div class=\"screenshot blank\"></div>\n\t\t\t<# } #>\n\t\t\t</div>\n\n\t\t\t<div class=\"theme-info\">\n\t\t\t\t<# if ( data.active ) { #>\n\t\t\t\t\t<span class=\"current-label\">");
    e(ctx, &__(ctx, "Active Theme"));
    e(ctx, "</span>\n\t\t\t\t<# } #>\n\t\t\t\t<h2 class=\"theme-name\">{{{ data.name }}}<span class=\"theme-version\">\n\t\t\t\t\t");
    printf(ctx, &__(ctx, "Version: %s"), &["{{ data.version }}"]);
    e(ctx, "\t\t\t\t</span></h2>\n\t\t\t\t<p class=\"theme-author\">\n\t\t\t\t\t");
    printf(ctx, &__(ctx, "By %s"), &["{{{ data.authorAndUri }}}"]);
    e(ctx, "\t\t\t\t</p>\n\n\t\t\t\t<# if ( ! data.compatibleWP || ! data.compatiblePHP ) { #>\n\t\t\t\t\t<div class=\"notice notice-error notice-alt notice-large\"><p>\n\t\t\t\t\t\t<# if ( ! data.compatibleWP && ! data.compatiblePHP ) { #>\n\t\t\t\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Both, true));
    e(ctx, "\t\t\t\t\t\t<# } else if ( ! data.compatibleWP ) { #>\n\t\t\t\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Wp, true));
    e(ctx, "\t\t\t\t\t\t<# } else if ( ! data.compatiblePHP ) { #>\n\t\t\t\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Php, true));
    e(ctx, "\t\t\t\t\t\t<# } #>\n\t\t\t\t\t</p></div>\n\t\t\t\t<# } #>\n\n\t\t\t\t<# if ( data.hasUpdate ) { #>\n\t\t\t\t\t<# if ( data.updateResponse.compatibleWP && data.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t\t<div class=\"notice notice-warning notice-alt notice-large\">\n\t\t\t\t\t\t\t<h3 class=\"notice-title\">");
    e(ctx, &__(ctx, "Update Available"));
    e(ctx, "</h3>\n\t\t\t\t\t\t\t{{{ data.update }}}\n\t\t\t\t\t\t</div>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<div class=\"notice notice-error notice-alt notice-large\">\n\t\t\t\t\t\t\t<h3 class=\"notice-title\">");
    e(ctx, &__(ctx, "Update Incompatible"));
    e(ctx, "</h3>\n\t\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\t\t<# if ( ! data.updateResponse.compatibleWP && ! data.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t\t\t\t\t");
    e(ctx, &new_version_incompat(ctx, Need::Both, "{{{ data.name }}}", true));
    e(ctx, "\t\t\t\t\t\t\t\t<# } else if ( ! data.updateResponse.compatibleWP ) { #>\n\t\t\t\t\t\t\t\t\t");
    e(ctx, &new_version_incompat(ctx, Need::Wp, "{{{ data.name }}}", true));
    e(ctx, "\t\t\t\t\t\t\t\t<# } else if ( ! data.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t\t\t\t\t");
    e(ctx, &new_version_incompat(ctx, Need::Php, "{{{ data.name }}}", true));
    e(ctx, "\t\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t\t</p>\n\t\t\t\t\t\t</div>\n\t\t\t\t\t<# } #>\n\t\t\t\t<# } #>\n\n\t\t\t\t<# if ( data.actions.autoupdate ) { #>\n\t\t\t\t\t");
    e(ctx, &wp_theme_auto_update_setting_template(ctx));
    e(ctx, "\t\t\t\t<# } #>\n\n\t\t\t\t<p class=\"theme-description\">{{{ data.description }}}</p>\n\n\t\t\t\t<# if ( data.parent ) { #>\n\t\t\t\t\t<p class=\"parent-theme\">\n\t\t\t\t\t\t");
    printf(ctx, &__(ctx, "This is a child theme of %s."), &["<strong>{{{ data.parent }}}</strong>"]);
    e(ctx, "\t\t\t\t\t</p>\n\t\t\t\t<# } #>\n\n\t\t\t\t<# if ( data.tags ) { #>\n\t\t\t\t\t<p class=\"theme-tags\"><span>");
    e(ctx, &__(ctx, "Tags:"));
    e(ctx, "</span> {{{ data.tags }}}</p>\n\t\t\t\t<# } #>\n\t\t\t</div>\n\t\t</div>\n\n\t\t<div class=\"theme-actions\">\n\t\t\t<div class=\"active-theme\">\n\t\t\t\t<a class=\"button button-compact button-primary customize load-customize hide-if-no-customize\"\n\t\t\t\t\thref=\"{{{ data.actions.customize }}}\"\n\t\t\t\t>");
    e(ctx, &__(ctx, "Customize"));
    e(ctx, "</a>\n\t\t\t\t");
    e(ctx, &current_theme_actions.join(" "));
    e(ctx, "\t\t\t</div>\n\n\t\t\t<div class=\"inactive-theme\">\n\t\t\t\t<# if ( data.compatibleWP && data.compatiblePHP ) { #>\n\t\t\t\t\t");
    let live_preview_aria_label = sprintf(&_x(ctx, "Live Preview %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<a class=\"button button-compact button-primary load-customize hide-if-no-customize\"\n\t\t\t\t\t\thref=\"{{{ data.actions.customize }}}\"\n\t\t\t\t\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &live_preview_aria_label));
    e(ctx, "\"\n\t\t\t\t\t>");
    e(ctx, &__(ctx, "Live Preview"));
    e(ctx, "</a>\n\n\t\t\t\t\t<# if ( data.actions.activate ) { #>\n\t\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Activate %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t\t<a class=\"button button-compact activate\"\n\t\t\t\t\t\t\thref=\"{{{ data.actions.activate }}}\"\n\t\t\t\t\t\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\"\n\t\t\t\t\t\t>");
    e(ctx, &__(ctx, "Activate"));
    e(ctx, "</a>\n\t\t\t\t\t<# } #>\n\t\t\t\t<# } else { #>\n\t\t\t\t\t");
    let live_preview_aria_label = sprintf(&_x(ctx, "Live Preview %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<a class=\"button button-compact button-primary hide-if-no-customize disabled\"\n\t\t\t\t\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &live_preview_aria_label));
    e(ctx, "\"\n\t\t\t\t\t>");
    e(ctx, &__(ctx, "Live Preview"));
    e(ctx, "</a>\n\n\t\t\t\t\t<# if ( data.actions.activate ) { #>\n\t\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Cannot Activate %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t\t<a class=\"button button-compact disabled\"\n\t\t\t\t\t\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\"\n\t\t\t\t\t\t>");
    e(ctx, &_x(ctx, "Cannot Activate", "theme"));
    e(ctx, "</a>\n\t\t\t\t\t<# } #>\n\t\t\t\t<# } #>\n\t\t\t</div>\n\n\t\t\t<# if ( ! data.active && data.actions['delete'] ) { #>\n\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Delete %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t<a class=\"button button-compact delete-theme\"\n\t\t\t\t\thref=\"{{{ data.actions['delete'] }}}\"\n\t\t\t\t\taria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\"\n\t\t\t\t>");
    e(ctx, &__(ctx, "Delete"));
    e(ctx, "</a>\n\t\t\t<# } #>\n\t\t</div>\n\t</div>\n</script>\n\n");
}
